use super::{BrainConfig, DateTime, Local, Path, PathBuf, SystemTime, meeting_note, read};
use chrono::NaiveDate;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Recap {
    pub title: String,
    pub decisions: Vec<String>,
    pub commitments: Vec<String>,
    pub urgent: Vec<String>,
}

fn deadline(line: &str) -> Option<NaiveDate> {
    let lower = line.to_lowercase();
    let date = lower
        .split_once("due ")
        .or_else(|| lower.split_once("due:"))?
        .1
        .trim_start()
        .get(..10)?;
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

fn normalized(title: &str) -> String {
    title
        .split(|ch: char| !ch.is_alphanumeric() && ch != '-')
        .filter(|word| !word.is_empty() && NaiveDate::parse_from_str(word, "%Y-%m-%d").is_err())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse(text: &str, filename: &str, owner: &str, today: NaiveDate) -> Recap {
    let mut recap = Recap {
        title: filename.to_owned(),
        ..Default::default()
    };
    let mut decisions = false;
    let mut fenced = false;
    let mut done = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            if let Some(title) = line.strip_prefix("# ") {
                recap.title = title.chars().take(120).collect();
            }
            let heading = normalized(line);
            decisions = matches!(
                heading.as_str(),
                "decisions" | "key decisions" | "decisions made"
            );
            done = matches!(
                heading.as_str(),
                "done" | "completed" | "transcript" | "full transcript"
            );
            continue;
        }
        if done || line.len() > 320 {
            continue;
        }
        let bullet = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
        let body = bullet.unwrap_or(line);
        let lower = body.to_lowercase();
        if lower.starts_with("[x]") {
            continue;
        }
        if decisions && bullet.is_some()
            || lower.starts_with("decision:")
            || lower.starts_with("agreed:")
        {
            if recap.decisions.len() < 3 {
                recap.decisions.push(body.to_owned())
            }
            continue;
        }
        let task = body.strip_prefix("[ ] ").unwrap_or(body);
        let clean = task.replace("**", "").to_lowercase();
        let assigned = clean.trim_start();
        if bullet.is_some()
            && (assigned.starts_with("@me ")
                || assigned.starts_with("me: ")
                || (owner != "you" && assigned.starts_with(&format!("{}: ", owner.to_lowercase()))))
        {
            if let Some(day) = deadline(task) {
                let remaining = (day - today).num_days();
                if (-14..=2).contains(&remaining) {
                    let label = match remaining {
                        0 => "Due today",
                        1 => "Due tomorrow",
                        2 => "Due in two days",
                        _ => "Overdue",
                    };
                    recap.urgent.push(format!("{label} · {task}"));
                }
            }
            if recap.commitments.len() < 5 {
                recap.commitments.push(task.to_owned());
            }
        }
    }
    recap
}

pub(super) fn scan(
    brain: &Path,
    files: &[(SystemTime, PathBuf)],
    config: &BrainConfig,
    now: DateTime<Local>,
) -> Vec<Recap> {
    let mut recaps = Vec::new();
    let mut series = std::collections::HashSet::new();
    for (modified, path) in files
        .iter()
        .filter(|(_, path)| meeting_note(&path.to_string_lossy()))
        .take(60)
    {
        if now
            .signed_duration_since(DateTime::<Local>::from(*modified))
            .num_days()
            > 45
        {
            break;
        }
        let Some(text) = read(&brain.join(path)) else {
            continue;
        };
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let recap = parse(&text, &name, &config.owner_label(), now.date_naive());
        if series.insert(normalized(&recap.title))
            && (!recap.commitments.is_empty() || !recap.decisions.is_empty())
        {
            recaps.push(recap);
        }
    }
    recaps
}

pub(super) fn previous(recaps: &[Recap], title: &str) -> Option<String> {
    let key = normalized(title);
    if key.is_empty() {
        return None;
    }
    let prior = recaps
        .iter()
        .find(|recap| normalized(&recap.title) == key)?;
    Some(format!(
        "Previous meeting: {}\nDecisions: {}\nCheck whether these assignments are still open: {}",
        prior.title,
        prior.decisions.join(" / "),
        prior.commitments.join(" / ")
    ))
}

pub(super) fn highlights(recaps: &[Recap]) -> Vec<String> {
    let mut items = Vec::new();
    for recap in recaps {
        for line in &recap.urgent {
            let item = format!("{} · {}", recap.title, line);
            if !items.contains(&item) {
                items.push(item)
            }
            if items.len() == 2 {
                break;
            }
        }
        if items.len() == 2 {
            break;
        }
    }
    if let Some(recap) = recaps.first() {
        if let Some(decision) = recap.decisions.first() {
            items.push(format!("{} · {decision}", recap.title));
        }
        if let Some(task) = recap
            .commitments
            .iter()
            .find(|task| !items.iter().any(|line| line.ends_with(task.as_str())))
        {
            items.push(format!("Check progress · {task}"));
        }
    }
    items.truncate(3);
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_specific_assignments_and_decisions_for_the_same_series() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 15).expect("date");
        let recap = parse(
            "# Launch review — 2026-12-08\n## Decisions\n- Start with 24 teams\n## Actions\n- [ ] Ada: draft launch plan due: 2026-12-16\n- [x] Ada: old work\n- Grace: prepare a memo\n## Transcript\n- @me unrelated quote",
            "fallback",
            "Ada",
            day,
        );
        assert_eq!(recap.decisions, ["Start with 24 teams"]);
        assert_eq!(recap.commitments.len(), 1);
        assert!(
            recap
                .urgent
                .first()
                .is_some_and(|line| line.starts_with("Due tomorrow"))
        );
        let recaps = [recap];
        assert_eq!(highlights(&recaps).len(), 2);
        assert!(
            previous(&recaps, "Launch review").is_some_and(|text| text.contains("draft launch"))
        );
        assert!(previous(&recaps, "Other launch review").is_none());
    }
}
