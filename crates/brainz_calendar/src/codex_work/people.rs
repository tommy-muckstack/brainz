use super::{CALENDAR, Invocation, grants, tools::slack};
use crate::{
    CalendarEvent, avatar_help,
    codex_work::{interview, proactive},
};
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Local, Utc};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, io::Write as _, path::Path};

const HEADER: &str =
    "| Name | Title | Slack handle | Slack user ID | GitHub login | GitHub ID | Verified on |";

fn meet_code(event: &CalendarEvent) -> Option<String> {
    let link = url::Url::parse(&avatar_help::meeting_link(event)?).ok()?;
    if link.scheme() != "https" || link.host_str() != Some("meet.google.com") {
        return None;
    }
    let code = link.path().trim_matches('/');
    (code.split('-').map(str::len).eq([3, 4, 3])
        && code.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'))
    .then(|| code.to_owned())
}

fn internal(email: &str) -> bool {
    email.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty()
            && domain.eq_ignore_ascii_case("tekmetric.com")
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    })
}

fn allowed(root: &Path) -> bool {
    root.join("people-enabled").is_file()
        && grants::Grants::load(root).is_ok_and(|g| {
            g.access(CALENDAR) == Some(grants::Access::Research) && g.current_native(CALENDAR)
        })
}

pub(crate) fn enabled(brain: &Path) -> bool {
    proactive::route(brain)
        .ok()
        .flatten()
        .is_some_and(|root| root.join("people-enabled").is_file())
}

pub(crate) fn set_enabled(brain: &Path, enable: bool) -> Result<()> {
    let root = proactive::route(brain)?.context("Open your paired Brain.")?;
    if enable {
        directory(brain)?;
        fs::create_dir_all(&root)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("people-enabled"))?;
    } else {
        fs::remove_file(root.join("people-enabled"))?;
    }
    Ok(())
}

fn directory(brain: &Path) -> Result<String> {
    let text = proactive::read(&brain.join("PEOPLE.md"))
        .context("No readable PEOPLE.md directory found.")?;
    ensure!(
        text.lines().filter(|line| *line == HEADER).count() == 1 && text.len() < 96 * 1024,
        "Check the PEOPLE.md directory format."
    );
    Ok(text)
}

fn insert(text: &str, person: &slack::Colleague) -> Option<String> {
    let mut lines = text.lines().collect::<Vec<_>>();
    let start = lines.iter().position(|line| *line == HEADER)? + 2;
    let mut index = start;
    for row in lines.get(start..)? {
        if !row.starts_with('|') {
            break;
        }
        let fields = row
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect::<Vec<_>>();
        if fields.len() != 7
            || fields[3] == person.id
            || fields[0].eq_ignore_ascii_case(&person.name)
            || (!person.handle.is_empty() && fields[2].eq_ignore_ascii_case(&person.handle))
        {
            return None;
        }
        index += 1;
    }
    if [&person.name, &person.title, &person.handle, &person.id]
        .iter()
        .any(|cell| {
            cell.len() > 150
                || cell.contains(['@', '|', '<', '>', '[', ']', '\\'])
                || cell.chars().any(char::is_control)
        })
    {
        return None;
    }
    let today = Local::now().date_naive();
    let row = format!(
        "| {} | {} | {} | {} | | | {today} |",
        person.name, person.title, person.handle, person.id
    );
    lines.insert(index, &row);
    let updated = format!("updated: {today}");
    if let Some(line) = lines
        .iter_mut()
        .take(start - 2)
        .find(|line| line.starts_with("updated: "))
    {
        *line = &updated;
    }
    Some(lines.join("\n") + if text.ends_with('\n') { "\n" } else { "" })
}

fn save(brain: &Path, person: &slack::Colleague) -> Result<()> {
    let path = brain.join("PEOPLE.md");
    let original = directory(brain)?;
    let Some(text) = insert(&original, person) else {
        return Ok(());
    };
    let mut temp = tempfile::NamedTempFile::new_in(brain)?;
    temp.as_file()
        .set_permissions(fs::symlink_metadata(&path)?.permissions())?;
    temp.write_all(text.as_bytes())?;
    ensure!(
        directory(brain)? == original,
        "Directory changed, retry next time"
    );
    temp.persist(path)?;
    Ok(())
}

pub(crate) async fn poll(
    brain: &Path,
    event: &CalendarEvent,
    started: DateTime<Local>,
    seen: &mut HashSet<String>,
) -> Result<()> {
    let Some(root) = proactive::route(brain)? else {
        return Ok(());
    };
    if !allowed(&root)
        || interview::hiring(event)
        || !event
            .attendee_emails
            .iter()
            .any(|address| internal(address))
    {
        return Ok(());
    }
    let Some(code) = meet_code(event) else {
        return Ok(());
    };
    directory(brain)?;
    let client = Invocation {
        root: &root,
        job: None,
        server: CALENDAR,
    };
    let filter = format!("space.meeting_code = \"{code}\" AND end_time IS NULL");
    let records = client
        .google(
            "meet conferenceRecords list",
            json!({"filter":filter}),
            Value::Null,
        )
        .await?;
    let Some([record]) = records["conferenceRecords"].as_array().map(Vec::as_slice) else {
        return Ok(());
    };
    let start =
        DateTime::parse_from_rfc3339(record["startTime"].as_str().context("Missing start")?)?
            .to_utc();
    if start < event.start.to_utc() - chrono::Duration::minutes(20)
        || start > Utc::now()
        || start > started.to_utc() + chrono::Duration::minutes(10)
    {
        return Ok(());
    }
    let parent = record["name"].as_str().context("Missing Meet record")?;
    ensure!(
        parent
            .strip_prefix("conferenceRecords/")
            .is_some_and(|id| !id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')),
        "Invalid Meet record"
    );
    let list = client
        .google(
            "meet conferenceRecords participants list",
            json!({"parent":parent,"pageSize":250}),
            Value::Null,
        )
        .await?;
    for participant in list["participants"].as_array().into_iter().flatten() {
        let Some(id) = participant["signedinUser"]["user"]
            .as_str()
            .and_then(|s| s.strip_prefix("users/"))
            .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
        else {
            continue;
        };
        if seen.contains(id) || !allowed(&root) {
            continue;
        }
        let profile=client.google("people people get",json!({"resourceName":format!("people/{id}"),"personFields":"emailAddresses","sources":["READ_SOURCE_TYPE_PROFILE"]}),Value::Null).await?;
        let Some(email) = profile["emailAddresses"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|item| {
                let address = item["value"].as_str()?;
                (item["metadata"]["verified"] == true
                    && internal(address)
                    && event
                        .attendee_emails
                        .iter()
                        .any(|invite| invite.eq_ignore_ascii_case(address)))
                .then_some(address)
            })
        else {
            seen.insert(id.to_owned());
            continue;
        };
        if let Some(person) = slack::colleague(email).await?
            && allowed(&root)
            && proactive::route(brain)?.as_ref() == Some(&root)
        {
            save(brain, &person)?;
        }
        seen.insert(id.to_owned());
    }
    Ok(())
}

#[test]
fn only_verified_internal_people_are_appended_once() {
    assert!(internal("j.smith@Tekmetric.com"));
    for bad in [
        "@tekmetric.com",
        "john@tekmetric.com.evil",
        "name@nottekmetric.com",
        "a@b@tekmetric.com",
        "foo\n@tekmetric.com",
    ] {
        assert!(!internal(bad))
    }
    let text =
        format!("# People\n{HEADER}\n| --- | --- | --- | --- | --- | --- | --- |\n\n## Rules\n");
    let mut person = slack::Colleague {
        name: "Test Person".into(),
        id: "U12345678".into(),
        handle: "test".into(),
        title: "PM".into(),
    };
    let next = insert(&text, &person).expect("new person");
    assert!(next.contains("| Test Person | PM | test | U12345678 | | |"));
    assert!(next.ends_with("\n\n## Rules\n"));
    assert!(insert(&next, &person).is_none());
    person.title = "secret@example.com".into();
    assert!(insert(&text, &person).is_none());
}

pub(super) fn attendance_read(args: &[String]) -> bool {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    matches!(
        args.as_slice(),
        ["meet", "conferenceRecords", "list", "--params", _]
            | [
                "meet",
                "conferenceRecords",
                "participants",
                "list",
                "--params",
                _
            ]
            | ["people", "people", "get", "--params", _]
    )
}
