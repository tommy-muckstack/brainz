use super::{Settings, digest};
use chrono::{DateTime, Local, Timelike as _};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Rule {
    Always,
    Ask,
    Never,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preferences {
    pub budget: Option<u8>,
    pub quiet: u8,
    pub rules: HashMap<String, Rule>,
}

impl Preferences {
    pub fn limit(&self) -> u8 {
        self.budget.unwrap_or(2).min(5)
    }
    pub fn quiet_label(&self) -> &'static str {
        match self.quiet {
            1 => "21–07",
            2 => "18–08",
            3 => "17–09",
            _ => "Off",
        }
    }
    fn quiet_now(&self, hour: u32) -> bool {
        match self.quiet {
            1 => !(7..21).contains(&hour),
            2 => !(8..18).contains(&hour),
            3 => !(9..17).contains(&hour),
            _ => false,
        }
    }
    pub(super) fn permits(&self, now: DateTime<Local>, seen: &HashMap<String, i64>) -> bool {
        !self.quiet_now(now.hour())
            && seen
                .values()
                .filter(|time| **time > now.timestamp() - 86400)
                .count()
                < usize::from(self.limit())
    }
}

pub(super) fn pattern(path: &Path, request: &str, verb: &str) -> String {
    let mut parts = vec![digest(&format!(
        "{}:{verb}",
        path.parent().unwrap_or_else(|| Path::new("")).display()
    ))];
    let lower = request.to_lowercase();
    for tag in lower
        .split_whitespace()
        .filter(|word| word.starts_with(['#', '@']) && *word != "@me")
        .take(4)
    {
        let tag = tag.trim_end_matches(['.', ',', '?', ':', '!']);
        if tag.len() > 1 {
            parts.push(digest(tag))
        }
    }
    let deliverable = lower.split_whitespace().find(|word| {
        matches!(
            word.trim_end_matches(['.', ',', '?']),
            "brief"
                | "memo"
                | "slides"
                | "agenda"
                | "email"
                | "summary"
                | "proposal"
                | "ticket"
                | "plan"
        )
    });
    if let Some(kind) = deliverable {
        parts.push(digest(kind.trim_end_matches(['.', ',', '?'])))
    }
    parts.sort();
    parts.dedup();
    let key = digest(&parts.join(":"));
    format!("{key}:{}", parts.join(":"))
}

pub(super) fn policy(
    settings: &Settings,
    category: &str,
    owned: bool,
    now: i64,
) -> Option<(i16, bool)> {
    let score = settings.score(category, now);
    let auto = match settings.preferences.rules.get(category) {
        Some(Rule::Never) => return None,
        Some(Rule::Always) => true,
        Some(Rule::Ask) => false,
        None if score <= -2 => return None,
        None => owned && score >= 0,
    };
    let affinity: i16 = category
        .split(':')
        .skip(1)
        .map(|part| i16::from(settings.score(part, now)))
        .sum();
    Some((i16::from(score) * 4 + affinity + i16::from(owned), auto))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_rules_ranking_and_recurrence() {
        let path = Path::new("meetings/a.md");
        let key = pattern(path, "@me draft an agenda for @Ada #Growth", "draft");
        let again = pattern(path, "@me draft another agenda for @ada #growth", "draft");
        assert_eq!(key, again);
        let other = pattern(path, "@me draft slides for @Grace #Launch", "draft");
        let mut settings = Settings::default();
        settings.respond(&key, true, 1);
        assert!(policy(&settings, &key, false, 2) > policy(&settings, &other, false, 2));
        assert!(policy(&settings, &key, false, 2).is_some_and(|(_, auto)| !auto));
        settings.preferences.rules.insert(key.clone(), Rule::Never);
        assert_eq!(policy(&settings, &again, true, 2), None);
        assert!(policy(&settings, &other, true, 2).is_some());
        settings.preferences.rules.insert(key.clone(), Rule::Ask);
        assert!(policy(&settings, &again, true, 2).is_some_and(|(_, auto)| !auto));
        settings.preferences.rules.insert(key.clone(), Rule::Always);
        assert!(policy(&settings, &again, false, 2).is_some_and(|(_, auto)| auto));
        assert!(!key.contains("ada"));
    }
    #[test]
    fn quiet_windows_cross_midnight_and_caps_roll() {
        let prefs = Preferences {
            budget: Some(1),
            quiet: 1,
            ..Default::default()
        };
        assert!(prefs.quiet_now(23) && prefs.quiet_now(6));
        assert!(!prefs.quiet_now(7) && !prefs.quiet_now(20));
        let now = Local::now();
        let prefs = Preferences { quiet: 0, ..prefs };
        assert!(!prefs.permits(now, &HashMap::from([("a".into(), now.timestamp())])));
        assert!(prefs.permits(now, &HashMap::from([("a".into(), now.timestamp() - 86400)])));
    }
}
