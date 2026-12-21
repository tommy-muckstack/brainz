use super::{Job, Status, grants, prepare_child_signals, tools, with_job};
use anyhow::{Context as _, Result, ensure};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use chrono::{DateTime, Duration, Utc};
use futures::FutureExt as _;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use smol::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    process::{Command, Stdio},
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

#[path = "people.rs"]
pub(crate) mod people;

const MAC_CALENDAR: &str = "brainz:mac-calendar";
const CALENDAR: &str = "brainz:calendar";
const MAIL: &str = "brainz:gmail";
pub(crate) const DRIVE: &str = "brainz:drive";
const SLIDES: &str = "brainz:slides";
const SHEETS: &str = "brainz:sheets";
pub(crate) const SALESFORCE: &str = "brainz:salesforce";
#[path = "product_tools.rs"]
mod product_tools;
const GITHUB: &str = "brainz:github";
const BROWSER: &str = "brainz:browser";
const NOTES: &str = "brainz:notes";
const DECISIONS: &str = "brainz:decisions";
pub(super) const LOOKER: &str = "brainz:looker";
use super::tools::slack::THREADS;
const SERVICES: [&str; 13] = [
    MAC_CALENDAR,
    THREADS,
    DECISIONS,
    NOTES,
    CALENDAR,
    MAIL,
    DRIVE,
    SLIDES,
    SHEETS,
    SALESFORCE,
    GITHUB,
    BROWSER,
    LOOKER,
];

pub(crate) fn label(server: &str) -> &str {
    match server {
        "greenhouse" => "Greenhouse",
        "brighthire" => "BrightHire",
        "mobbin" => "Mobbin",
        "mixpanel" => "Mixpanel",
        "looker" => "Looker",
        LOOKER => "Looker API",
        THREADS => "Slack threads",
        NOTES => "Brain notes",
        DECISIONS => "Decision history",
        MAC_CALENDAR => "Mac Calendar",
        CALENDAR => "Google Calendar",
        DRIVE => "Drive & Docs",
        SLIDES => "Google Slides",
        SHEETS => "Google Sheets",
        SALESFORCE => "Salesforce",
        MAIL => "Gmail",
        GITHUB => "GitHub CLI",
        BROWSER => "Browser tests",
        "brainz:workflow" => "Brainz",
        _ => server,
    }
}

fn playwright() -> PathBuf {
    paths::home_dir().join(".config/brainz/actions/node_modules/playwright")
}

pub(crate) fn executable(server: &str) -> Option<PathBuf> {
    if server == MAC_CALENDAR {
        let helper = std::env::current_exe()
            .ok()?
            .with_file_name("brainz-calendar");
        return helper.is_file().then_some(helper);
    }
    if matches!(server, CALENDAR | MAIL | DRIVE | SLIDES | SHEETS) {
        let local = paths::home_dir()
            .join(".config/brainz/actions/node_modules/@googleworkspace/cli/bin/gws");
        if local.is_file() {
            return Some(local);
        }
        let launcher = paths::home_dir().join(".config/brainz/actions/node_modules/.bin/gws");
        if launcher.is_file() {
            return Some(launcher);
        }
    }
    let name = match server {
        CALENDAR | MAIL | DRIVE | SLIDES | SHEETS => "gws",
        SALESFORCE => "sf",
        GITHUB => "gh",
        BROWSER if playwright().join("package.json").is_file() => "node",
        _ => return None,
    };
    [
        paths::home_dir().join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]
    .into_iter()
    .map(|dir| dir.join(name))
    .find(|file| file.is_file())
}

pub(super) fn installed() -> Vec<&'static str> {
    SERVICES
        .into_iter()
        .filter(|name| {
            matches!(*name, NOTES | DECISIONS | THREADS)
                || (*name == LOOKER && crate::looker::revision().is_some())
                || executable(name).is_some()
        })
        .collect()
}

pub(super) fn fingerprint(server: &str) -> Option<String> {
    if server == LOOKER {
        return crate::looker::revision();
    }
    if server == THREADS {
        return Some("explicit-slack-thread-v1".into());
    }
    if server == DECISIONS {
        return Some("project-decisions-v1".into());
    }
    if server == NOTES {
        return Some("local-note-search-v1".into());
    }
    let path = executable(server)?.canonicalize().ok()?;
    let mut hash = Sha256::new();
    hash.update(server);
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(format!("{:?}", path.metadata().ok()?.modified().ok()?));
    if server == BROWSER {
        hash.update(std::fs::read(playwright().join("package.json")).ok()?);
    }
    Some(format!("{:x}", hash.finalize()))
}

pub(super) fn allowed_remote(entry: &Value) -> bool {
    let name = entry["tool"].as_str().unwrap_or_default();
    if name.starts_with("browser_")
        || name.contains("uploadAttachment")
        || matches!(name, "Get_Project_Token" | "Get-Project-Token")
    {
        return false;
    }
    if entry["server"] == LOOKER {
        return matches!(
            name,
            "get_looks" | "get_dashboards" | "get_dashboard" | "run_look" | "query"
        ) && entry["annotations"]["readOnlyHint"] == true
            && entry["annotations"]["destructiveHint"] != true;
    }
    if entry["server"]
        .as_str()
        .is_some_and(|server| server.to_lowercase().contains("mobbin"))
    {
        return matches!(name, "search_screens" | "search_flows" | "search_sections")
            && entry["annotations"]["readOnlyHint"] != false
            && entry["annotations"]["destructiveHint"] != true;
    }
    if entry["server"]
        .as_str()
        .is_some_and(|server| server.to_lowercase().contains("looker"))
    {
        return matches!(
            name,
            "get_looks"
                | "get_dashboards"
                | "run_look"
                | "run_dashboard"
                | "get_models"
                | "get_explores"
                | "get_dimensions"
                | "get_measures"
                | "query"
        ) && entry["annotations"]["readOnlyHint"] == true
            && entry["annotations"]["destructiveHint"] != true;
    }
    if entry["server"]
        .as_str()
        .is_some_and(|server| server.to_lowercase().contains("mixpanel"))
    {
        return matches!(
            name.replace('-', "_").as_str(),
            "Get_Business_Context"
                | "Search_Entities"
                | "List_Dashboards"
                | "Get_Projects"
                | "Get_Metric"
                | "Get_Report"
                | "Get_Experiment"
                | "List_Experiments"
                | "Run_Query"
                | "Get_Events"
                | "Get_Query_Schema"
                | "Get_Dashboard"
                | "Search_Prior_Experiments"
        );
    }
    if entry["annotations"]["readOnlyHint"] == true
        && entry["annotations"]["destructiveHint"] != true
    {
        return true;
    }
    matches!(
        name,
        "createJiraIssue"
            | "editJiraIssue"
            | "transitionJiraIssue"
            | "addOrEditJiraIssueComment"
            | "slack_send_message"
            | "slack_post_message"
            | "create_pull_request"
            | "create_branch"
            | "push_files"
            | "create_or_update_file"
            | "add_issue_comment"
            | "notion-create-pages"
            | "notion-update-page"
            | "notion-create-comment"
            | "notion-update-data-source"
            | "notion-search"
            | "notion-fetch"
            | "getJiraIssue"
            | "searchJiraIssuesUsingJql"
            | "getAccessibleAtlassianResources"
            | "pull_request_read"
            | "get_file_contents"
            | "search_code"
            | "search"
            | "fetch"
    )
}

pub(super) fn catalog(server: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut add = |tool: &str, read: bool, desc: &str, params: &str| {
        let mut properties = serde_json::Map::new();
        let mut required = Vec::new();
        for field in params.split_whitespace() {
            let key = field.trim_end_matches('?');
            if field == key {
                required.push(key)
            }
            let spec = match key {
                "attendees" | "to" => json!({"type":"array","items":{"type":"string"}}),
                "slides" => {
                    json!({"type":"array","minItems":1,"maxItems":10,"items":{"type":"object","additionalProperties":false,"properties":{"title":{"type":"string"},"body":{"type":"string"}},"required":["title","body"]}})
                }
                "rows" => {
                    json!({"type":"array","items":{"type":"array","items":{"type":"string"}}})
                }
                "minutes" | "number" => json!({"type":"integer"}),
                "steps" => {
                    json!({"type":"array","items":{"type":"object","properties":{"click":{"type":"string"},"expect":{"type":"string"}}}})
                }
                _ => json!({"type":"string"}),
            };
            properties.insert(key.to_owned(), spec);
        }
        out.push(json!({"server":server,"tool":tool,"annotations":{"readOnlyHint":read,"destructiveHint":false},"description":desc,
            "input":{"type":"object","required":required,"additionalProperties":false,"properties":properties}}));
    };
    match server {
        LOOKER => {
            add(
                "get_looks",
                true,
                "Find up to 20 saved Looks by part of a title.",
                "title",
            );
            add(
                "get_dashboards",
                true,
                "Find up to 20 Looker dashboards by part of a title.",
                "title",
            );
            add(
                "get_dashboard",
                true,
                "List tiles and saved look_id or query_id for a dashboard. Dashboard filters do not carry into standalone results.",
                "dashboard_id",
            );
            add(
                "run_look",
                true,
                "Run an existing Look by ID. At most 100 rows. Cite its ID and flag possible truncation.",
                "look_id",
            );
            add(
                "query",
                true,
                "Run an existing Looker query by ID, up to 100 rows. No SQL or dashboard filters. Cite its ID and flag possible truncation.",
                "query_id",
            );
        }
        DECISIONS => add(
            "search_decisions",
            true,
            "Find up to five local decisions and outcomes in the same project by topic keyword. Cite document title and decision ID. Results exclude untracked chat and notes.",
            "query",
        ),
        NOTES => add(
            "search_notes",
            true,
            "Find up to three relevant note excerpts from the paired Brain. Sends excerpts only to the selected model.",
            "query",
        ),
        MAC_CALENDAR => {
            add(
                "find_events",
                true,
                "Find timed events by title in writable Mac calendars. RFC3339 start and end with offsets (31 days max).",
                "query start end",
            );
            add(
                "move_event",
                false,
                "Move one occurrence in Mac Calendar. Copy matching fields from find_events exactly and supply new start and end in RFC3339 to whole seconds. Check status for failure.",
                "id title calendar version original_start original_end start end",
            );
        }
        CALENDAR => {
            add(
                "find_events",
                true,
                "Find timed occurrences you organize on your primary calendar. Search by title and RFC3339 range with offsets.",
                "query start end",
            );
            add(
                "move_event",
                false,
                "Move one existing invite and notify guests. Copy exact fields from find_events and add new RFC3339 start and end with offsets.",
                "id title version original_start original_end start end",
            );
            add(
                "check_availability",
                true,
                "Find shared free slots in one workday. RFC3339 start and end with offsets, duration in minutes, all guest emails. Always includes primary calendar.",
                "attendees start end minutes",
            );
            add(
                "schedule_meeting",
                false,
                "Recheck primary and every guest, then invite only if all are free. Exact RFC3339 times with offsets, guest emails and agenda.",
                "attendees start end title agenda",
            );
        }
        MAIL => {
            add(
                "search_email",
                true,
                "Search Gmail and return up to 10 message IDs.",
                "query",
            );
            add(
                "read_email",
                true,
                "Get the subject, sender, date and snippet of a Gmail message.",
                "id",
            );
            add(
                "send_email",
                false,
                "Send a plain text email to the exact email addresses shown.",
                "to subject body",
            );
        }
        DRIVE => {
            add(
                "search_drive",
                true,
                "Find Drive documents by title.",
                "query",
            );
            add("read_document", true, "Read a Google document by ID.", "id");
            add(
                "create_document",
                false,
                "Create a blank private Google document. Then propose text separately.",
                "title",
            );
            add(
                "append_document",
                false,
                "Append text to this Google document.",
                "id body",
            );
        }
        SLIDES => {
            add(
                "read_presentation",
                true,
                "Read text from up to 30 slides by Google presentation ID.",
                "id",
            );
            add(
                "create_presentation",
                false,
                "Create a blank Google Slides presentation. Then propose append_slides separately.",
                "title",
            );
            add(
                "append_slides",
                false,
                "Append 1–10 editable title and body slides by Google presentation ID. One claim per slide, evidence and source in the body. Anyone with access can see them.",
                "id slides",
            );
        }
        SHEETS => {
            add(
                "read_sheet",
                true,
                "Read formatted values from an A1 rectangle up to 100 rows by 26 columns. Optional tab name.",
                "id range tab?",
            );
            add(
                "create_spreadsheet",
                false,
                "Create a Google Sheet with up to 100 rows of literal text, including a header. No formulas.",
                "title rows",
            );
        }
        SALESFORCE => {
            add(
                "opportunity_summary",
                true,
                "Salesforce opportunity counts by stage and won status, filtered by opportunity name and close date. Period is LAST_N_DAYS:30, LAST_N_DAYS:90, THIS_QUARTER or LAST_QUARTER. Do not infer subscriptions or customer counts.",
                "keyword period",
            );
            add(
                "case_summary",
                true,
                "Salesforce case counts by reason and status matching a subject and creation date. Period is LAST_N_DAYS:30, LAST_N_DAYS:90, THIS_QUARTER or LAST_QUARTER.",
                "keyword period",
            );
        }
        GITHUB => {
            add(
                "get_pull_request",
                true,
                "Read a GitHub PR by owner/repo and number. Watch /merged for true.",
                "repo number",
            );
            add(
                "get_ci",
                true,
                "Check the exact commit SHA. Watch /passed for true when all checks passed.",
                "repo sha",
            );
            add(
                "get_file",
                true,
                "Read a small UTF-8 source file at a Git ref.",
                "repo path branch",
            );
            add(
                "create_branch",
                false,
                "Create a branch under brainz/ from a full commit SHA.",
                "repo branch sha",
            );
            add(
                "commit_file",
                false,
                "Write one source file to a brainz/ branch. Supply current blob SHA for an update.",
                "repo path branch message body sha?",
            );
            add(
                "run_tests",
                false,
                "Dispatch a named existing GitHub Actions test workflow on a brainz/ branch.",
                "repo workflow branch",
            );
            add(
                "create_pull_request",
                false,
                "Open a draft PR from a brainz/ branch.",
                "repo branch base title body",
            );
        }
        BROWSER => add(
            "browser_test",
            false,
            "Run up to 12 same-origin steps in a fresh isolated browser. Use click or expect with visible text. No credentials. Use a test URL.",
            "url steps",
        ),
        _ => {}
    }
    out
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
        .context("Missing text")
}

fn plain<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    let value = text(v, key)?;
    ensure!(!value.chars().any(char::is_control), "Invalid characters");
    Ok(value)
}

fn addresses(v: &Value, key: &str) -> Result<Vec<String>> {
    let values = v[key].as_array().context("Missing addresses")?;
    ensure!((1..=25).contains(&values.len()), "Check recipients");
    let mut addresses = Vec::new();
    for value in values {
        let email = value
            .as_str()
            .context("Invalid address")?
            .to_ascii_lowercase();
        let (name, domain) = email.split_once('@').context("Check email")?;
        ensure!(
            !name.is_empty()
                && domain.contains('.')
                && email.len() <= 254
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
                && domain
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                && !addresses.contains(&email),
            "Check email address"
        );
        addresses.push(email);
    }
    Ok(addresses)
}

fn time(v: &Value, key: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(plain(v, key)?)?.to_utc())
}

struct Meeting {
    calendars: Vec<String>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    minutes: i64,
}
impl Meeting {
    fn new(args: &Value, invite: bool, now: DateTime<Utc>) -> Result<Self> {
        let mut calendars = addresses(args, "attendees")?;
        calendars.push("primary".into());
        let start = time(args, "start")?;
        let end = time(args, "end")?;
        ensure!(
            start > now && end > start && end - start <= Duration::days(1),
            "Select a future time within one day"
        );
        let minutes = if invite {
            (end - start).num_minutes()
        } else {
            args["minutes"].as_i64().context("Missing duration")?
        };
        ensure!(
            (5..=480).contains(&minutes) && end - start >= Duration::minutes(minutes),
            "Invalid duration"
        );
        Ok(Self {
            calendars,
            start,
            end,
            minutes,
        })
    }
    fn request(&self) -> Value {
        json!({"timeMin":self.start,"timeMax":self.end,"items":self.calendars.iter().map(|id|json!({"id":id})).collect::<Vec<_>>()})
    }
    fn slots(&self, result: &Value, invite: bool) -> Result<Vec<Value>> {
        let mut busy = Vec::new();
        for id in &self.calendars {
            let item = &result["calendars"][id];
            ensure!(
                item["errors"].is_null() || item["errors"] == json!([]),
                "Unknown availability"
            );
            for interval in item["busy"].as_array().context("Missing availability")? {
                let start = time(interval, "start")?;
                let end = time(interval, "end")?;
                ensure!(end > start, "Invalid busy interval");
                busy.push((start, end));
            }
        }
        let mut slots = Vec::new();
        let mut start = self.start;
        while start + Duration::minutes(self.minutes) <= self.end && slots.len() < 5 {
            let end = if invite {
                self.end
            } else {
                start + Duration::minutes(self.minutes)
            };
            if busy.iter().all(|(a, b)| *a >= end || *b <= start) {
                slots.push(json!({"start":start,"end":end}));
            }
            if invite {
                break;
            }
            start += Duration::minutes(15);
        }
        Ok(slots)
    }
}

fn segment(value: &str) -> Result<&str> {
    ensure!(
        value.len() <= 160
            && !value.is_empty()
            && !value.starts_with(['.', '-'])
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte)),
        "Invalid identifier"
    );
    Ok(value)
}

fn sha(value: &str) -> Result<&str> {
    ensure!(
        value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Expected a full commit or blob SHA"
    );
    Ok(value)
}

fn github(tool: &str, args: &Value) -> Result<(String, String, Option<Value>)> {
    let (owner, repo) = plain(args, "repo")?
        .split_once('/')
        .context("Missing repository")?;
    let base = format!("repos/{}/{}", segment(owner)?, segment(repo)?);
    let mut method = "GET";
    let mut body = None;
    let branch = || -> Result<&str> {
        let branch = plain(args, "branch")?;
        segment(
            branch
                .strip_prefix("brainz/")
                .context("Use a brainz/ branch")?,
        )?;
        Ok(branch)
    };
    let path = match tool {
        "get_pull_request" => format!(
            "pulls/{}",
            args["number"]
                .as_u64()
                .filter(|n| *n > 0)
                .context("Invalid PR")?
        ),
        "get_ci" => format!(
            "commits/{}/check-runs?per_page=100",
            sha(plain(args, "sha")?)?
        ),
        "get_file" | "commit_file" => {
            let path = plain(args, "path")?;
            for part in path.split('/') {
                segment(part)?;
            }
            if tool == "get_file" {
                let reference = plain(args, "branch")?;
                for part in reference.split('/') {
                    segment(part)?;
                }
                format!("contents/{path}?ref={reference}")
            } else {
                method = "PUT";
                let mut data = json!({"message":plain(args,"message")?,"branch":branch()?,"content":STANDARD.encode(text(args,"body")?)});
                if let Some(raw) = args.get("sha") {
                    data["sha"] = json!(sha(raw.as_str().context("Invalid SHA")?)?)
                }
                body = Some(data);
                format!("contents/{path}")
            }
        }
        "create_branch" => {
            method = "POST";
            body = Some(
                json!({"ref":format!("refs/heads/{}",branch()?),"sha":sha(plain(args,"sha")?)?}),
            );
            "git/refs".into()
        }
        "run_tests" => {
            method = "POST";
            body = Some(json!({"ref":branch()?}));
            format!(
                "actions/workflows/{}/dispatches",
                segment(plain(args, "workflow")?)?
            )
        }
        "create_pull_request" => {
            method = "POST";
            body = Some(
                json!({"head":branch()?,"base":segment(plain(args,"base")?)?,"title":plain(args,"title")?,"body":text(args,"body")?,"draft":true}),
            );
            "pulls".into()
        }
        _ => anyhow::bail!("Unsupported GitHub request"),
    };
    Ok((method.into(), format!("{base}/{path}"), body))
}

fn github_result(tool: &str, result: Value) -> Result<Value> {
    match tool {
        "get_ci" => {
            let checks = result["check_runs"].as_array().context("Missing checks")?;
            let complete = result["total_count"].as_u64() == Some(checks.len() as u64);
            Ok(
                json!({"passed":complete && !checks.is_empty() && checks.iter().all(|c|c["conclusion"]=="success"),"checks":checks.iter().map(|c|json!({"name":c["name"],"status":c["status"],"conclusion":c["conclusion"]})).collect::<Vec<_>>()}),
            )
        }
        "get_pull_request" => Ok(
            json!({"merged":result["merged"],"state":result["state"],"title":result["title"],"head":result["head"]["sha"],"base":result["base"]["sha"],"merge_commit":result["merge_commit_sha"],"url":result["html_url"]}),
        ),
        "get_file" => {
            let bytes = STANDARD.decode(text(&result, "content")?.replace('\n', ""))?;
            ensure!(bytes.len() <= 16000, "File too large");
            Ok(json!({"sha":result["sha"],"body":String::from_utf8(bytes)?}))
        }
        _ => {
            Ok(json!({"status":"accepted","url":result["html_url"],"sha":result["commit"]["sha"]}))
        }
    }
}

#[derive(Default)]
pub(crate) struct Invite {
    pub url: Option<String>,
    pub files: Vec<(String, String)>,
}

fn match_invite(data: &Value, uid: &str, start: DateTime<Utc>) -> Option<Invite> {
    if data.get("nextPageToken").is_some() {
        return None;
    }
    let mut matches = data["items"].as_array()?.iter().filter(|event| {
        event["iCalUID"].as_str() == Some(uid)
            && event["status"] != "cancelled"
            && event["start"]["dateTime"]
                .as_str()
                .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
                .is_some_and(|time| time == start)
    });
    let event = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let url = event["htmlLink"]
        .as_str()
        .filter(|value| {
            url::Url::parse(value).is_ok_and(|url| {
                url.scheme() == "https"
                    && matches!(
                        url.host_str(),
                        Some("calendar.google.com" | "www.google.com")
                    )
            })
        })
        .map(str::to_owned);
    let files = event["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .take(25)
        .filter_map(|item| {
            Some((
                item["title"].as_str().unwrap_or("Attachment").to_owned(),
                item["fileUrl"].as_str()?.to_owned(),
            ))
        })
        .collect();
    Some(Invite { url, files })
}

pub(crate) async fn meeting_invite(root: &Path, event: &crate::CalendarEvent) -> Option<Invite> {
    lookup_invite(root, event, None).await
}

pub(super) async fn lookup_invite(
    root: &Path,
    event: &crate::CalendarEvent,
    job: Option<&Job>,
) -> Option<Invite> {
    let uid = event.external_uid.as_deref()?.strip_suffix("@google.com")?;
    if uid.is_empty()
        || !uid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return None;
    }
    let uid = format!("{uid}@google.com");
    let granted = || {
        let provider = job.map_or_else(brainz_ai::AvatarProvider::current, |j| j.provider);
        grants::Grants::load_for(root, provider).is_ok_and(|g| {
            g.access(CALENDAR) == Some(grants::Access::Research) && g.current_native(CALENDAR)
        })
    };
    if !granted() {
        return None;
    }
    let start = event.start.to_utc();
    let query = json!({
        "calendarId":"primary", "iCalUID":uid, "singleEvents":true, "timeMin":start.to_rfc3339(),
        "timeMax":(start+Duration::seconds(1)).to_rfc3339(), "fields":"nextPageToken,items(iCalUID,status,start,htmlLink,attachments(fileUrl,title))"
    });
    let response = Invocation {
        root,
        job,
        server: CALENDAR,
    }
    .google("calendar events list", query, Value::Null)
    .await
    .ok()?;
    if !granted() {
        return None;
    }
    match_invite(&response, &uid, start)
}

pub(super) fn prep_enabled(grants: &grants::Grants) -> bool {
    [CALENDAR, DRIVE, SLIDES, SHEETS].iter().any(|server| {
        grants.access(server) == Some(grants::Access::Research) && grants.current_native(server)
    })
}

pub(crate) fn google_file(link: &str) -> Option<(&'static str, String)> {
    let url = url::Url::parse(link).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("docs.google.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let path = url.path_segments()?.collect::<Vec<_>>();
    let (kind, id) = match path.as_slice() {
        [kind, "d", id, ..] | [kind, "u", _, "d", id, ..] => (*kind, *id),
        _ => return None,
    };
    let server = match kind {
        "document" => DRIVE,
        "presentation" => SLIDES,
        "spreadsheets" => SHEETS,
        _ => return None,
    };
    Some((server, segment(id).ok()?.to_owned()))
}

// The sidebar only needs metadata. Keep this separate from reading the
// document body for a worker, and never resolve arbitrary links on the web.
fn title_args(id: &str) -> [String; 5] {
    [
        "docs".into(),
        "documents".into(),
        "get".into(),
        "--params".into(),
        json!({"documentId":id, "fields":"documentId,title"}).to_string(),
    ]
}

fn is_title_lookup(args: &[String]) -> bool {
    let Some(params) = args
        .last()
        .and_then(|arg| serde_json::from_str::<Value>(arg).ok())
    else {
        return false;
    };
    params["documentId"]
        .as_str()
        .is_some_and(|id| segment(id).is_ok() && args == title_args(id))
}

pub(crate) async fn document_title(root: &Path, id: &str) -> Option<String> {
    segment(id).ok()?;
    let provider = brainz_ai::AvatarProvider::current();
    let granted = || {
        provider == brainz_ai::AvatarProvider::current()
            && super::proactive::Settings::load(root).is_ok_and(|s| s.connected_prep)
            && grants::Grants::load_for(root, provider).is_ok_and(|g| {
                g.access(DRIVE) == Some(grants::Access::Research) && g.current_native(DRIVE)
            })
    };
    if !granted() {
        return None;
    }
    let data = Invocation {
        root,
        job: None,
        server: DRIVE,
    }
    .invoke(&title_args(id), None)
    .await
    .ok()?;
    if !granted() || data["documentId"].as_str()? != id {
        return None;
    }
    let title = data["title"].as_str()?.trim();
    (!title.is_empty()).then(|| title.chars().take(256).collect())
}

#[test]
fn sidebar_doc_lookup_only_accepts_the_exact_title_request() {
    assert!(is_title_lookup(&title_args("doc_1")));
    assert!(!is_title_lookup(&title_args("../another")));
    let mut args = title_args("doc_1");
    args[4] = json!({"documentId":"doc_1","fields":"body"}).to_string();
    assert!(!is_title_lookup(&args));
    assert!(!is_title_lookup(&title_args("doc_1")[..4]));
}

pub(super) async fn prep_file(root: &Path, job: &Job, server: &str, id: &str) -> Option<String> {
    let permitted = || {
        super::proactive::Settings::load(root).is_ok_and(|s| s.connected_prep)
            && grants::Grants::load_for(root, job.provider).is_ok_and(|g| {
                g.access(server) == Some(grants::Access::Research) && g.current_native(server)
            })
    };
    if !permitted() {
        return None;
    }
    let tool = match server {
        DRIVE => "read_document",
        SLIDES => "read_presentation",
        SHEETS => "read_sheet",
        _ => return None,
    };
    super::stage(root, job, "Reading attachment", Some(server)).ok()?;
    let value = Invocation {
        root,
        job: Some(job),
        server,
    }
    .run(tool, &json!({"id":id,"range":"A1:J40"}))
    .await
    .ok()?;
    if !permitted() {
        return None;
    }
    let body = match server {
        DRIVE => value["body"].as_str()?.trim().to_owned(),
        SLIDES => value["slides"]
            .as_array()?
            .iter()
            .filter_map(|s| s["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        SHEETS => serde_json::to_string(value["rows"].as_array()?).ok()?,
        _ => return None,
    };
    if body.trim().is_empty() {
        return None;
    }
    let title = value["title"].as_str().unwrap_or("Spreadsheet");
    Some(format!("{title}\n{body}"))
}

#[test]
fn links_only_the_requested_occurrence() {
    let time = Utc::now();
    let event = json!({"start":{"dateTime":time.to_rfc3339()},"iCalUID":"abc","htmlLink":"https://calendar.google.com/event?eid=abc","attachments":[{"title":"Agenda","fileUrl":"https://docs.google.com/document/d/example"}]});
    let data = json!({"items":[event]});
    assert_eq!(
        match_invite(&data, "abc", time)
            .expect("matched invite")
            .files[0]
            .0,
        "Agenda"
    );
    assert!(match_invite(&data, "other", time).is_none());
    assert!(match_invite(&data, "abc", time + Duration::days(7)).is_none());
    assert!(match_invite(&json!({"items":[event,event]}), "abc", time).is_none());
}

#[path = "integrations_calendar.rs"]
mod calendar;

struct Invocation<'a> {
    root: &'a Path,
    job: Option<&'a Job>,
    server: &'a str,
}
impl Invocation<'_> {
    #[allow(
        clippy::disallowed_methods,
        reason = "check task cancellation and bound external CLI runtime off the UI thread"
    )]
    async fn invoke(&self, args: &[String], input: Option<Value>) -> Result<Value> {
        let directory = tempfile::tempdir()?;
        let mut process =
            std::process::Command::new(executable(self.server).context("Missing connector")?);
        prepare_child_signals(&mut process);
        process
            .current_dir(directory.path())
            .args(args)
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .env("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_HOST", "github.com")
            .env_remove("NODE_OPTIONS");
        if self.job.is_none() {
            ensure!(
                input.is_none()
                    && ((self.server == CALENDAR
                        && (args.starts_with(&[
                            "calendar".into(),
                            "events".into(),
                            "list".into()
                        ]) || people::attendance_read(args)))
                        || (self.server == DRIVE && is_title_lookup(args))),
                "Only invite, attendance and document title lookups are allowed"
            );
        }
        let check = || -> Result<()> {
            let Some(job) = self.job else {
                return Ok(());
            };
            ensure!(
                with_job(self.root, job.work.id, |j| j.revision == job.revision
                    && j.work.status == Status::Working
                    && !j.dismissed)?,
                "Request cancelled"
            );
            Ok(())
        };
        check()?;
        let mut child = Command::from(process).kill_on_drop(true).spawn()?;
        let mut stdin = child.stdin.take().context("Missing stdin")?;
        if let Some(value) = input {
            stdin.write_all(&serde_json::to_vec(&value)?).await?;
        }
        drop(stdin);
        let mut bytes = Vec::new();
        let mut output = child
            .stdout
            .take()
            .context("Missing output")?
            .take(2_000_001);
        let mut done = Box::pin(async {
            output.read_to_end(&mut bytes).await?;
            ensure!(
                bytes.len() <= 2_000_000 && child.status().await?.success(),
                "Connector reported an error"
            );
            if bytes.is_empty() {
                return Ok(Value::Null);
            }
            Ok::<Value, anyhow::Error>(serde_json::from_slice(&bytes)?)
        });
        let started = Instant::now();
        loop {
            if let Some(result) = done.as_mut().now_or_never() {
                return result;
            }
            check()?;
            if started.elapsed().as_secs() >= 90 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "Connector timed out",
                )
                .into());
            }
            smol::Timer::after(std::time::Duration::from_millis(100)).await;
        }
    }

    async fn google(&self, endpoint: &str, params: Value, body: Value) -> Result<Value> {
        let mut args = endpoint
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !params.is_null() {
            args.extend(["--params".into(), params.to_string()]);
        }
        if !body.is_null() {
            args.extend(["--json".into(), body.to_string()]);
        }
        self.invoke(&args, None).await
    }

    async fn calendar(&self, args: &Value, invite: bool) -> Result<Value> {
        let meeting = Meeting::new(args, invite, Utc::now())?;
        let response = self
            .google("calendar freebusy query", Value::Null, meeting.request())
            .await?;
        let Ok(slots) = meeting.slots(&response, invite) else {
            return Ok(json!({"status":"availability_unknown","sent":false}));
        };
        if !invite || slots.is_empty() || meeting.start <= Utc::now() {
            return Ok(json!({"sent":false,"available":slots}));
        }
        let guests = addresses(args, "attendees")?
            .iter()
            .map(|email| json!({"email":email}))
            .collect::<Vec<_>>();
        let event = json!({
            "summary":plain(args,"title")?,
            "description":text(args,"agenda")?,
            "start":{"dateTime":meeting.start},
            "end":{"dateTime":meeting.end},
            "attendees":guests
        });
        let result = self
            .google(
                "calendar events insert",
                json!({"calendarId":"primary","sendUpdates":"all"}),
                event,
            )
            .await?;
        Ok(json!({"event":text(&result,"id")?,"url":result["htmlLink"],"sent":true}))
    }

    async fn mail(&self, tool: &str, args: &Value) -> Result<Value> {
        match tool {
            "search_email" => {
                let query = json!({"userId":"me","q":plain(args,"query")?,"maxResults":10});
                self.google("gmail users messages list", query, Value::Null)
                    .await
            }
            "read_email" => {
                let query = json!({"userId":"me","id":segment(plain(args,"id")?)?,
                    "format":"metadata","metadataHeaders":["Subject","From","Date"]});
                let result = self
                    .google("gmail users messages get", query, Value::Null)
                    .await?;
                Ok(json!({"headers":result["payload"]["headers"],"snippet":result["snippet"]}))
            }
            "send_email" => {
                let raw = email(args)?;
                let response = self
                    .google(
                        "gmail users messages send",
                        json!({"userId":"me"}),
                        json!({"raw":raw}),
                    )
                    .await?;
                Ok(json!({"sent":true,"id":text(&response,"id")?}))
            }
            _ => anyhow::bail!("Unknown mail action"),
        }
    }

    async fn docs(&self, tool: &str, args: &Value) -> Result<Value> {
        match tool {
            "search_drive" => {
                let search = plain(args, "query")?
                    .replace('\\', "\\\\")
                    .replace('\'', "\\'");
                let query = json!({
                    "q":format!("trashed = false and name contains '{search}'"),
                    "pageSize":10,"fields":"files(id,name,webViewLink,modifiedTime)"
                });
                self.google("drive files list", query, Value::Null).await
            }
            "create_document" => {
                self.google(
                    "docs documents create",
                    Value::Null,
                    json!({"title":plain(args,"title")?}),
                )
                .await
            }
            "read_document" => {
                let query = json!({"documentId":segment(plain(args,"id")?)?});
                let result = self
                    .google("docs documents get", query, Value::Null)
                    .await?;
                let mut body = String::new();
                for block in result["body"]["content"]
                    .as_array()
                    .context("Document unavailable")?
                {
                    if let Some(items) = block["paragraph"]["elements"].as_array() {
                        for item in items {
                            if let Some(part) = item["textRun"]["content"].as_str() {
                                body.push_str(part)
                            }
                        }
                    }
                }
                Ok(
                    json!({"title":result["title"],"body":body.chars().take(14000).collect::<String>(),"partial":true}),
                )
            }
            "append_document" => {
                let query = json!({"documentId":segment(plain(args,"id")?)?});
                let body = json!({"requests":[{"insertText":{"endOfSegmentLocation":{},"text":text(args,"body")?}}]});
                self.google("docs documents batchUpdate", query, body).await
            }
            _ => anyhow::bail!("Unknown document action"),
        }
    }

    async fn run(&self, tool: &str, args: &Value) -> Result<Value> {
        match self.server {
            MAC_CALENDAR => {
                ensure!(
                    matches!(tool, "find_events" | "move_event"),
                    "Unknown calendar action"
                );
                self.invoke(
                    &["--reviewed-action".into(), tool.into()],
                    Some(args.clone()),
                )
                .await
            }
            CALENDAR => match tool {
                "find_events" => self.find_events(args).await,
                "move_event" => self.move_event(args).await,
                "check_availability" | "schedule_meeting" => {
                    self.calendar(args, tool == "schedule_meeting").await
                }
                _ => anyhow::bail!("Unknown calendar action"),
            },
            MAIL => self.mail(tool, args).await,
            DRIVE => self.docs(tool, args).await,
            SLIDES | SHEETS | SALESFORCE => self.product_tool(tool, args).await,
            GITHUB => {
                let (method, path, body) = github(tool, args)?;
                let mut command = vec![
                    "api".into(),
                    "--hostname".into(),
                    "github.com".into(),
                    "--method".into(),
                    method,
                    path,
                ];
                if body.is_some() {
                    command.extend(["--input".into(), "-".into()]);
                }
                if let Some(spec) = self.job.and_then(|j| j.notification.as_ref()) {
                    let user = self
                        .invoke(
                            &[
                                "api".into(),
                                "--hostname".into(),
                                "github.com".into(),
                                "user".into(),
                            ],
                            None,
                        )
                        .await?;
                    let account = user["id"]
                        .as_u64()
                        .context("Missing GitHub user")?
                        .to_string();
                    ensure!(
                        spec.account.as_ref().is_none_or(|a| a == &account),
                        "Account changed"
                    );
                    let mut result = github_result(tool, self.invoke(&command, body).await?)?;
                    result["account"] = json!(account);
                    Ok(result)
                } else {
                    github_result(tool, self.invoke(&command, body).await?)
                }
            }
            BROWSER => {
                validate_browser(args)?;
                let program = include_str!("browser.cjs");
                let module = playwright().to_string_lossy().into_owned();
                self.invoke(&["-e".into(), program.into(), module], Some(args.clone()))
                    .await
            }
            _ => anyhow::bail!("Unknown connector"),
        }
    }
}

fn validate_browser(args: &Value) -> Result<()> {
    let url = url::Url::parse(plain(args, "url")?)?;
    let local = url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    ensure!(
        (url.scheme() == "https" || local) && url.username().is_empty() && url.password().is_none(),
        "Use an HTTPS or local development URL"
    );
    let steps = args["steps"].as_array().context("Missing steps")?;
    ensure!(
        !steps.is_empty() && steps.len() <= 12,
        "Supply 1 to 12 steps"
    );
    for step in steps {
        ensure!(
            step.as_object().is_some_and(|map| map.len() == 1)
                && (plain(step, "click").is_ok() || plain(step, "expect").is_ok()),
            "Invalid browser step"
        );
    }
    Ok(())
}

fn email(args: &Value) -> Result<String> {
    let recipients = addresses(args, "to")?.join(", ");
    let subject = STANDARD.encode(plain(args, "subject")?);
    let body = STANDARD.encode(text(args, "body")?);
    let body = body
        .as_bytes()
        .chunks(76)
        .map(std::str::from_utf8)
        .collect::<std::result::Result<Vec<_>, _>>()?
        .join("\r\n");
    Ok(URL_SAFE_NO_PAD.encode(format!("To: {recipients}\r\nSubject: =?utf-8?B?{subject}?=\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{body}\r\n")))
}

fn decisions(
    jobs: &[Job],
    series: &std::collections::HashMap<String, Option<String>>,
    project: Option<&str>,
    query: &str,
) -> Value {
    let terms = query
        .split_whitespace()
        .map(str::to_lowercase)
        .take(8)
        .collect::<Vec<_>>();
    let mut matches = Vec::new();
    for job in jobs {
        if job.dismissed
            || job.work.status != Status::Ready
            || super::project_for(&job.work, series) != project
        {
            continue;
        }
        for part in job
            .work
            .sections
            .iter()
            .filter(|part| part.decision_source.is_some() && part.kind() == "Decision")
        {
            let content = format!("{} {}", part.title, part.body).to_lowercase();
            let score = terms.iter().filter(|term| content.contains(*term)).count();
            if score > 0 {
                matches.push((score, part));
            }
        }
    }
    matches.sort_by_key(|(score, part)| std::cmp::Reverse((*score, part.at)));
    let results = matches
        .into_iter()
        .take(5)
        .map(|(_, part)| {
            let mut excerpt = part.body.chars().take(1200).collect::<String>();
            // Preserve the outcome at the end of long records as well as the initial bet.
            let remainder = &part.body[excerpt.len()..];
            let remaining = remainder.chars().count();
            if remaining > 600 {
                excerpt.push_str(" … ");
            }
            excerpt.extend(remainder.chars().skip(remaining.saturating_sub(600)));
            json!({
                "id": part.key,
                "title": part.title,
                "updated": part.at,
                "review_on": part.review_on,
                "reviewed": part.done,
                "observations": part.watch.iter().flat_map(|watch| watch.findings.iter().map(|finding| json!({
                    "theme":finding.theme, "feedback":finding.vote, "worked":watch.outcome(finding)
                }))).take(3).collect::<Vec<_>>(),
                "excerpt": excerpt
            })
        })
        .collect::<Vec<_>>();
    json!({"decisions":results})
}

pub(super) async fn discover(root: &Path, job: &mut Job, entries: &mut Vec<Value>) -> Result<()> {
    let grants = grants::Grants::load_for(root, job.provider)?;
    for name in installed() {
        if name == THREADS {
            continue;
        }
        if grants.access(name).is_some() && grants.current_native(name) {
            entries.extend(catalog(name));
        }
    }
    if !job
        .tools
        .approved
        .as_ref()
        .is_some_and(|c| c["server"].as_str().is_some_and(|s| SERVICES.contains(&s)))
    {
        return Ok(());
    }
    let call = job.tools.approved.take().context("Expired action")?;
    let server = text(&call, "server")?;
    let tool = text(&call, "tool")?;
    ensure!(
        tools::permitted(entries, &call)
            && (!job.tools.polling || grants::recognized_read(&call, entries))
            && (!job.tools.research || grants.automatic(&call, entries)),
        "Connector access changed"
    );
    ensure!(
        !job.product_research() || grants::recognized_read(&call, entries),
        "Read-only research"
    );
    ensure!(
        job.tools.polling
            || job.tools.research
            || fingerprint(server) == job.tools.native_fingerprint,
        "Tool installation changed"
    );
    let input = &call["arguments"];
    let schema = entries
        .iter()
        .find(|entry| entry["server"] == server && entry["tool"] == tool)
        .context("Unknown tool")?;
    ensure!(
        input.as_object().is_some_and(|object| object
            .keys()
            .all(|key| schema["input"]["properties"].get(key).is_some())),
        "Unknown arguments"
    );
    crate::activity::record(root, job.provider.name(), "Action", Some(job.work.id), tool);
    super::stage(root, job, "Using tool", Some(server))?;
    let mut history = json!({"call":call});
    let response = if server == LOOKER {
        let account = fingerprint(server).context("Reconnect Looker")?;
        ensure!(
            grants.current_native(server)
                && (job.tools.research
                    || job.tools.polling
                    || job.tools.native_fingerprint.as_ref() == Some(&account)),
            "Looker connection changed"
        );
        history["connection"] = json!(account);
        if let Some(spec) = &job.notification {
            crate::looker::watch_read(account, input, spec.url.clone(), spec.account.clone())
                .await?
        } else {
            crate::looker::run(account, tool, input).await?
        }
    } else if matches!(server, NOTES | DECISIONS) {
        let brain = job.brain.as_deref().context("Brain unavailable")?;
        ensure!(
            super::proactive::route(brain)?.as_deref() == Some(root),
            "Pairing changed"
        );
        let query = plain(input, "query")?;
        if server == DECISIONS {
            let queues = super::queues()?;
            let queue = queues.get(root).context("Missing decision history")?;
            decisions(
                &queue.jobs,
                &queue.series_projects,
                job.work.project_id.as_deref(),
                query,
            )
        } else {
            if grants.access(NOTES) == Some(super::grants::Access::Research)
                && !job.tools.polling
                && job.automatic.is_none()
            {
                json!({"excerpts":super::proactive::search_brains(brain,query,job.provider)?})
            } else {
                json!({"excerpts":super::proactive::matching_notes(brain,query)?})
            }
        }
    } else {
        Invocation {
            job: Some(job),
            root,
            server,
        }
        .run(tool, input)
        .await?
    };
    super::stage(root, job, "Reading result", Some(server))?;
    ensure!(response.to_string().len() <= 64000, "Result too large");
    history["response"] = response;
    job.tools.history.push(history);
    if !job.tools.polling {
        with_job(root, job.work.id, |current| {
            if current.revision == job.revision && current.work.status == Status::Working {
                current.tools.history = job.tools.history.clone();
            }
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decisions_are_explicit_scoped_and_reviewed_by_default() {
        let mut task = Job::new("Draft".into(), None, Some("alpha".into()));
        task.update(Status::Ready, "Ready");
        task.work.sections = vec![
            crate::dot_work::Section {
                key: "live:question:1".into(),
                body: "activation private conversation".into(),
                ..Default::default()
            },
            crate::dot_work::Section {
                key: "live:decision:1".into(),
                title: "Activation".into(),
                body: "Test fewer steps".into(),
                decision_source: Some("live:question:1".into()),
                ..Default::default()
            },
        ];
        task.work.series_key = Some("series".into());
        let mut other = task.clone();
        other.work.series_key = None;
        other.work.project_id = Some("beta".into());
        let jobs = vec![task, other];
        let found = decisions(&jobs, &Default::default(), Some("alpha"), "activation");
        assert_eq!(found["decisions"].as_array().map(Vec::len), Some(1));
        assert!(!found.to_string().contains("private conversation"));
        let series = [("series".into(), Some("beta".into()))]
            .into_iter()
            .collect();
        assert_eq!(
            decisions(&jobs, &series, Some("alpha"), "activation")["decisions"],
            json!([])
        );
        assert_eq!(
            decisions(&jobs, &Default::default(), None, "activation")["decisions"],
            json!([])
        );
        assert_eq!(
            decisions(&jobs, &Default::default(), Some("alpha"), "unrelated")["decisions"],
            json!([])
        );
        let call = json!({"server":DECISIONS,"tool":"search_decisions","arguments":{"query":"activation"}});
        assert!(grants::recognized_read(&call, &catalog(DECISIONS)));
        assert!(!grants::Grants::default().automatic(&call, &catalog(DECISIONS)));
    }

    #[test]
    fn scheduling_checks_guests_and_organizer_and_fails_closed() -> Result<()> {
        let request = json!({"start":"2027-02-01T09:00:00-05:00","end":"2027-02-01T10:00:00-05:00",
            "minutes":30,"attendees":["amy@example.org"]});
        let now = DateTime::parse_from_rfc3339("2027-01-31T00:00:00Z")?.to_utc();
        let meeting = Meeting::new(&request, false, now)?;
        let invite = Meeting::new(&request, true, now)?;
        assert_eq!(
            meeting.request()["items"],
            json!([{"id":"amy@example.org"},{"id":"primary"}])
        );
        let mut result = json!({"calendars":{"primary":{"busy":[]}}});
        assert!(invite.slots(&result, true).is_err());
        result["calendars"]["amy@example.org"] =
            json!({"busy":[],"errors":[{"reason":"notFound"}]});
        assert!(invite.slots(&result, true).is_err());
        result["calendars"]["amy@example.org"] = json!({"busy":[]});
        assert_eq!(invite.slots(&result, true)?.len(), 1);
        result["calendars"]["primary"]["busy"] =
            json!([{"start":"2027-02-01T14:00:00Z","end":"2027-02-01T14:30:00Z"}]);
        assert!(invite.slots(&result, true)?.is_empty());
        assert_eq!(
            meeting.slots(&result, false)?,
            vec![json!({"start":"2027-02-01T14:30:00Z","end":"2027-02-01T15:00:00Z"})]
        );
        result["calendars"]["amy@example.org"]["busy"] =
            json!([{"start":"2027-02-01T14:59:00Z","end":"2027-02-01T15:15:00Z"}]);
        assert!(meeting.slots(&result, false)?.is_empty());
        assert!(Meeting::new(&request, true, meeting.end).is_err());
        Ok(())
    }

    #[test]
    fn email_preview_cannot_add_hidden_recipients() -> Result<()> {
        let mut args = json!({"to":["a@example.org"],"subject":"Follow up","body":"Hello"});
        let encoded = email(&args)?;
        let body = String::from_utf8(URL_SAFE_NO_PAD.decode(encoded)?)?;
        assert!(body.starts_with("To: a@example.org\r\nSubject:"));
        args["to"] = json!(["a@example.org\r\nBcc: o@example.org"]);
        assert!(email(&args).is_err());
        args["to"] = json!(["a@example.org"]);
        args["subject"] = json!("Meeting\nBcc: someone");
        assert!(email(&args).is_err());
        Ok(())
    }

    #[test]
    fn browser_only_accepts_visible_text_steps_on_web_pages() {
        let mut request = json!({"url":"http://localhost:3020","steps":[{"click":"Sign in"},{"expect":"Welcome"}]});
        assert!(validate_browser(&request).is_ok());
        for value in [
            "file:///tmp/test",
            "https://user:pass@example.org",
            "http://example.org",
        ] {
            request["url"] = json!(value);
            assert!(validate_browser(&request).is_err());
        }
        request["url"] = json!("https://example.org");
        request["steps"] = json!([{"evaluate":"document.cookie"}]);
        assert!(validate_browser(&request).is_err());
    }

    #[test]
    fn restricted_github_paths_and_ci_status() -> Result<()> {
        let mut call = json!({"repo":"acme/shop","branch":"brainz/test","path":"src/lib.rs","message":"Update","body":"sample"});
        let (method, path, body) = github("commit_file", &call)?;
        assert_eq!(method, "PUT");
        assert_eq!(path, "repos/acme/shop/contents/src/lib.rs");
        assert_eq!(body.context("Missing payload")?["branch"], "brainz/test");
        call["branch"] = json!("main");
        assert!(github("commit_file", &call).is_err());
        for path in [
            "../other",
            "src/../../config",
            "file?ref=main",
            ".github/workflows/build.yml",
        ] {
            call["path"] = json!(path);
            assert!(github("get_file", &call).is_err());
        }
        for (count, checks, passed) in [
            (0, json!([]), false),
            (1, json!([{"conclusion":"success"}]), true),
            (2, json!([{"conclusion":"success"}]), false),
            (1, json!([{"conclusion":null}]), false),
        ] {
            assert_eq!(
                github_result("get_ci", json!({"total_count":count,"check_runs":checks}))?["passed"],
                passed
            );
        }
        Ok(())
    }

    #[test]
    fn design_and_analytics_reads_require_safe_tools_and_annotations() {
        for (server, tool, allowed) in [
            ("mobbin", "search_screens", true),
            ("mobbin", "search_sections", true),
            ("mobbin", "search_flows", true),
            ("mobbin", "add_comment", false),
            ("mobbin", "save_content", false),
            ("mobbin", "create_collection", false),
            ("mixpanel", "Get-Business-Context", true),
            ("mixpanel", "Get-Projects", true),
            ("mixpanel", "Search-Entities", true),
            ("mixpanel", "Get-Report", true),
            ("mixpanel", "Get_Report", true),
            ("mixpanel", "Run-Query", true),
            ("mixpanel", "Get-Project-Token", false),
            ("mixpanel", "Create-Dashboard", false),
            ("looker", "run_look", true),
            ("looker", "query", true),
            ("looker", "make_look", false),
            ("looker", "query_sql", false),
        ] {
            let call = json!({"server":server,"tool":tool,"arguments":{"query":"onboarding"}});
            let mut entry =
                json!({"server":server,"tool":tool,"annotations":{"readOnlyHint":true}});
            assert_eq!(allowed_remote(&entry), allowed);
            assert_eq!(
                grants::recognized_read(&call, std::slice::from_ref(&entry)),
                allowed
            );
            entry["annotations"]["destructiveHint"] = json!(true);
            assert!(!grants::recognized_read(&call, &[entry]));
        }
    }

    #[test]
    fn native_looker_only_exposes_bounded_report_reads() {
        let tools = catalog(LOOKER);
        assert_eq!(tools.len(), 5);
        for tool in &tools {
            let request =
                json!({"server":LOOKER,"tool":tool["tool"],"arguments":{"title":"activation"}});
            assert!(grants::recognized_read(&request, &tools));
            assert!(!grants::Grants::default().automatic(&request, &tools));
        }
    }

    #[test]
    fn no_builtin_write_is_eligible_for_unattended_execution() {
        for name in SERVICES {
            for entry in catalog(name) {
                if entry["annotations"]["readOnlyHint"] == true {
                    continue;
                }
                let call = json!({"server":name,"tool":entry["tool"],"arguments":{}});
                let mut forged = entry;
                forged["annotations"]["readOnlyHint"] = json!(true);
                assert!(!grants::recognized_read(&call, &[forged]));
            }
        }
    }
}
