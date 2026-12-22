//! Brainz: the deterministic signals pass behind the Themes tab. Every number
//! here comes from `git log` on the brain; no model is involved. Output lands
//! in `ops/themes/` (`signals.json`, the generated block of `themes.md`), and
//! `pins.md` / `vocabulary.md` are read for curation but never rewritten once
//! they exist.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use anyhow::{Context as _, Result, bail};
use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::brain_config::BrainConfig;

pub const SIGNALS_NAME: &str = "signals.json";
pub const THEMES_NAME: &str = "themes.md";
pub const PINS_NAME: &str = "pins.md";
pub const VOCABULARY_NAME: &str = "vocabulary.md";

/// The default trend window; `themes.window_weeks` in `brainz.toml` overrides it.
pub const SERIES_WEEKS: usize = 12;
/// Lines carrying these anywhere are open loops, not topics; the pass keeps
/// them out of term extraction and collects them separately.
pub const LOOP_MARKERS: &[char] = &['⏳', '⏰'];
/// A line that *starts* with a warning is a flag, not a topic; one that
/// mentions a warning mid-sentence (a long status callout) still counts.
const WARNING_MARKER: char = '⚠';
/// Momentum above this is shown as `x20+`: a ratio over a tiny prior is
/// noise dressed as precision.
pub const MOMENTUM_CAP: f64 = 20.0;
/// A term needs this much weight over at least `MIN_WEEKS` distinct weeks to
/// become a theme on its own; pinned terms skip the bar.
const MIN_WEIGHT: u32 = 5;
const MIN_WEEKS: usize = 2;
/// Momentum is only ranked when the last two weeks carry this much weight,
/// so a theme with three mentions can't top the Rising list.
const MOMENTUM_SUPPORT: u32 = 5;
/// A theme with no prior history needs this much recent weight to count as
/// new and rising; otherwise every fresh proper noun would top the list.
const NEW_SUPPORT: u32 = 8;
const RISING_MIN: f64 = 1.2;
const FADING_MAX: f64 = 0.5;
/// Fading needs real history first: at least this much weight in the six
/// weeks before the last two.
const FADING_PRIOR_MIN: u32 = 6;
const LIST_LIMIT: usize = 10;
const TOP_LIMIT: usize = 6;
const MIN_TERM_CHARS: usize = 3;
const MAX_TERM_CHARS: usize = 60;
const MAX_RUN_WORDS: usize = 4;

const GENERATED_START: &str = "<!-- generated:start -->";
const GENERATED_END: &str = "<!-- generated:end -->";
const NARRATIVE_START: &str = "<!-- narrative:start -->";
const NARRATIVE_END: &str = "<!-- narrative:end -->";

const STOPLIST: &[&str] = &[
    "claude",
    "read",
    "status",
    "next",
    "the",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "tues",
    "wed",
    "thu",
    "thur",
    "thurs",
    "fri",
    "sat",
    "sun",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
    "note",
    "notes",
    "todo",
    "done",
    "yes",
    "no",
    "see",
    "also",
    "this",
    "that",
    "new",
    "last",
    "first",
    "not",
    "and",
    "but",
    "for",
    "with",
    "all",
    "any",
    "from",
    "into",
    "only",
    "over",
    "than",
    "then",
    "when",
    "what",
    "who",
    "why",
    "how",
    "are",
    "was",
    "were",
    "will",
    "can",
    "must",
    "should",
    "never",
    "always",
    "every",
    "each",
    "more",
    "most",
    "some",
    "such",
    "very",
    "just",
    "now",
    "here",
    "there",
    "out",
    "off",
    "own",
    "today",
    "tomorrow",
    "yesterday",
    "week",
    "day",
    "time",
    "update",
    "updated",
    "open",
    "closed",
    "pending",
    "why",
    "because",
    "before",
    "after",
    "one",
    "two",
    "three",
    "total",
    "source",
    "et",
    "pdf",
    "png",
    "docx",
    "link",
    "links",
    "file",
    "files",
    "folder",
    "email",
];
/// Threads need this much total weight, so a term that brushed three folders
/// once does not read as a cross-folder thread.
const THREAD_MIN_TOTAL: u32 = 15;
const THREAD_LIMIT: usize = 20;
/// Bold spans and wiki links longer than this are sentences, not terms.
const MAX_TERM_WORDS: usize = 4;
/// More digits than this means a date, a time, or an id.
const MAX_TERM_DIGITS: usize = 3;

const VOCABULARY_SEEDS: &[&str] = &[
    "PLG", "PLS", "MCP", "WHOOP", "ACP", "ICP", "OKR", "ARR", "NPS", "SEO", "CTA",
];

/// Bumped when `signals.json` gains fields the tabs need; an older file is
/// still read (missing fields default) and the tabs schedule a fresh pass.
pub const SCHEMA: u32 = 3;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Signals {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub(super) source_fingerprint: String,
    pub generated_at: String,
    pub commit: String,
    pub commits: usize,
    pub weeks: Vec<String>,
    pub themes: Vec<Theme>,
    pub threads: Vec<Thread>,
    /// Every current ⏳ and ⏰ line in the brain, oldest first.
    #[serde(default, deserialize_with = "lenient_loops")]
    pub open_loops: Vec<OpenLoop>,
    /// Per-folder counts now and a week ago (the older summary table).
    #[serde(default, alias = "open_loops_by_folder")]
    pub open_loop_counts: Vec<OpenLoopCounts>,
    /// `YYYY-MM` labels for `Theme::months`, from the first commit to now.
    #[serde(default)]
    pub months: Vec<String>,
    pub rising: Vec<String>,
    /// Themes with no history before the last two weeks.
    pub fresh: Vec<String>,
    pub fading: Vec<String>,
    pub run_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Theme {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: ThemeCategory,
    pub total: u32,
    pub weeks_active: usize,
    pub series: Vec<u32>,
    /// Mean of the last two weeks over the mean of the six before; `None`
    /// when the prior six weeks are empty (see `is_new`).
    pub momentum: Option<f64>,
    pub recent: u32,
    pub prior: u32,
    pub is_new: bool,
    /// All-time weight per month, aligned with `Signals::months`.
    #[serde(default)]
    pub months: Vec<u32>,
    pub folders: Vec<Weighted>,
    pub files: Vec<Weighted>,
    pub people: Vec<Weighted>,
    pub pinned: bool,
    pub hidden: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeCategory {
    People,
    Places,
    #[default]
    Things,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct ThemeFilters {
    pub people: bool,
    pub places: bool,
    pub things: bool,
}

impl Default for ThemeFilters {
    fn default() -> Self {
        Self {
            people: false,
            places: false,
            things: true,
        }
    }
}

impl ThemeFilters {
    pub fn includes(self, category: ThemeCategory) -> bool {
        match category {
            ThemeCategory::People => self.people,
            ThemeCategory::Places => self.places,
            ThemeCategory::Things => self.things,
        }
    }

    pub fn toggle(&mut self, category: ThemeCategory) {
        let value = match category {
            ThemeCategory::People => &mut self.people,
            ThemeCategory::Places => &mut self.places,
            ThemeCategory::Things => &mut self.things,
        };
        *value = !*value;
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Weighted {
    pub name: String,
    pub weight: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Thread {
    pub theme: String,
    pub folders: Vec<String>,
    pub links: Vec<LinkCheck>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LinkCheck {
    pub from: String,
    pub from_file: String,
    pub to: String,
    pub to_file: String,
    pub linked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct OpenLoopCounts {
    pub folder: String,
    pub now: u32,
    pub week_ago: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenLoop {
    pub file: String,
    /// One-based line number at HEAD.
    pub line: u32,
    pub text: String,
    /// `⏳` (waiting on someone else) or `⏰` (owed by the brain's owner).
    pub marker: String,
    /// `YYYY-MM-DD` the line was last written, from `git blame`.
    pub first_seen: String,
    pub folder: String,
    pub counterparty: Option<String>,
}

impl OpenLoop {
    pub fn owed_by_owner(&self) -> bool {
        self.marker == "⏰"
    }

    pub fn age_days(&self, today: NaiveDate) -> i64 {
        NaiveDate::parse_from_str(&self.first_seen, "%Y-%m-%d")
            .map(|seen| (today - seen).num_days().max(0))
            .unwrap_or(0)
    }
}

/// Older `signals.json` files kept per-folder counts under this key; they
/// read as "no loops yet" instead of failing the whole file.
fn lenient_loops<'de, D>(deserializer: D) -> std::result::Result<Vec<OpenLoop>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Vec<serde_json::Value> = Vec::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

pub fn has_loop_marker(line: &str) -> bool {
    if line.chars().any(|c| LOOP_MARKERS.contains(&c)) {
        return true;
    }
    line.trim_start_matches(['-', '*', ' ', '>', '\t'])
        .starts_with(WARNING_MARKER)
}

/// "2 owed by Ada, 5 waiting, oldest 23 days" for callouts.
pub fn open_loops_summary(loops: &[OpenLoop], owner: &str, today: NaiveDate) -> String {
    let owed = loops.iter().filter(|l| l.owed_by_owner()).count();
    let waiting = loops.len() - owed;
    let oldest = loops.iter().map(|l| l.age_days(today)).max().unwrap_or(0);
    if loops.is_empty() {
        return "no open loops".to_owned();
    }
    format!("{owed} owed by {owner}, {waiting} waiting, oldest {oldest} days")
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pins {
    pub pin: Vec<String>,
    pub rename: Vec<(String, String)>,
    pub merge: Vec<(Vec<String>, String)>,
    pub hide: Vec<String>,
}

impl Pins {
    /// Maps a raw term key onto its curated key, following renames and
    /// merges, and returns the display name to use when one was given.
    fn canonical(&self, key: &str) -> (String, Option<String>) {
        for (from, to) in &self.rename {
            if from == key {
                return (normalize_key(to), Some(to.clone()));
            }
        }
        for (sources, target) in &self.merge {
            if sources.iter().any(|source| source == key) {
                return (normalize_key(target), Some(target.clone()));
            }
        }
        (key.to_owned(), None)
    }

    fn is_pinned(&self, key: &str) -> bool {
        self.pin.iter().any(|pin| pin == key)
    }

    fn is_hidden(&self, key: &str) -> bool {
        self.hide.iter().any(|hide| hide == key)
    }
}

/// `- pin: x`, `- rename: a => b`, `- merge: a, b => c`, `- hide: x`.
/// Anything else, including HTML comments, is ignored.
pub fn parse_pins(text: &str) -> Pins {
    let mut pins = Pins::default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("<!--") {
            continue;
        }
        let Some(rest) = line.strip_prefix("- ") else {
            continue;
        };
        let Some((kind, value)) = rest.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match kind.trim() {
            "pin" => pins.pin.push(normalize_key(value)),
            "hide" => pins.hide.push(normalize_key(value)),
            "rename" => {
                if let Some((from, to)) = value.split_once("=>") {
                    pins.rename
                        .push((normalize_key(from), to.trim().to_owned()));
                }
            }
            "merge" => {
                if let Some((sources, target)) = value.split_once("=>") {
                    let sources = sources
                        .split(',')
                        .map(normalize_key)
                        .filter(|source| !source.is_empty())
                        .collect::<Vec<_>>();
                    if !sources.is_empty() {
                        pins.merge.push((sources, target.trim().to_owned()));
                    }
                }
            }
            _ => {}
        }
    }
    pins
}

/// Lowercase, punctuation stripped to spaces, single-spaced.
pub fn normalize_key(term: &str) -> String {
    let mut key = String::with_capacity(term.len());
    let mut last_space = true;
    for ch in term.chars() {
        let ch = ch.to_ascii_lowercase();
        if ch.is_alphanumeric() || ch == '-' || ch == '&' || ch == '\'' {
            key.push(ch);
            last_space = false;
        } else if !last_space {
            key.push(' ');
            last_space = true;
        }
    }
    key.trim().to_owned()
}

fn is_stopword(word: &str, extra: &[String]) -> bool {
    let word = word.to_ascii_lowercase();
    STOPLIST.contains(&word.as_str()) || extra.iter().any(|stop| stop.eq_ignore_ascii_case(&word))
}

/// A term the pass will count, with the display casing to show for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Term {
    pub key: String,
    pub display: String,
}

fn make_term(display: &str, stop_words: &[String]) -> Option<Term> {
    let display = display
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '&');
    let key = normalize_key(display);
    if is_speaker_placeholder(&key) {
        return None;
    }
    if key.chars().count() < MIN_TERM_CHARS || key.chars().count() > MAX_TERM_CHARS {
        return None;
    }
    if key
        .chars()
        .all(|c| c.is_ascii_digit() || c == '-' || c == ' ')
    {
        return None;
    }
    if key.chars().filter(|c| c.is_ascii_digit()).count() > MAX_TERM_DIGITS {
        return None;
    }
    if key.split(' ').count() > MAX_TERM_WORDS {
        return None;
    }
    // snake_case identifiers (WHOOP metric names, code) are not themes.
    if display.contains('_') {
        return None;
    }
    if key.split(' ').any(|word| is_stopword(word, stop_words)) {
        return None;
    }
    Some(Term {
        key,
        display: display.to_owned(),
    })
}

fn is_speaker_placeholder(key: &str) -> bool {
    let words: Vec<_> = key.split_whitespace().collect();
    match words.as_slice() {
        ["speaker"] => true,
        ["speaker", label] => {
            label.chars().all(|ch| ch.is_ascii_digit())
                || matches!(
                    *label,
                    "unclear" | "unknown" | "unidentified" | "one" | "two" | "three" | "four"
                )
        }
        ["unknown" | "unclear" | "unidentified", "speaker"] => true,
        _ => false,
    }
}

/// The proper-noun vocabulary built from the repo plus the acronym allowlist.
#[derive(Debug, Default, Clone)]
pub struct Vocabulary {
    entries: Vec<(String, String, ThemeCategory)>,
    stop_words: Vec<String>,
}

impl Vocabulary {
    pub fn from_tree<'a>(
        paths: impl IntoIterator<Item = &'a String>,
        acronyms: &[String],
        config: &BrainConfig,
    ) -> Self {
        let people_prefix = format!("{}/", config.people_dir.trim_end_matches('/'));
        let places_prefix = format!("{}/", config.places_dir.trim_end_matches('/'));
        let folder_prefixes: Vec<String> = config
            .vocabulary_folders
            .iter()
            .map(|folder| format!("{}/", folder.trim_end_matches('/')))
            .collect();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        let mut add = |stem: &str,
                       category: ThemeCategory,
                       entries: &mut Vec<(String, String, ThemeCategory)>| {
            let display = title_case(stem);
            let key = normalize_key(&display);
            if key.chars().count() < MIN_TERM_CHARS || !seen.insert(key.clone()) {
                return;
            }
            entries.push((key, display, category));
        };
        for path in paths {
            if let Some(stem) = path
                .strip_prefix(people_prefix.as_str())
                .and_then(|rest| rest.strip_suffix(".md"))
                && !stem.contains('/')
                && stem != "CLAUDE"
            {
                add(stem, ThemeCategory::People, &mut entries);
            }
            if let Some(stem) = path
                .strip_prefix(places_prefix.as_str())
                .and_then(|rest| rest.strip_suffix(".md"))
                && !stem.contains('/')
                && stem != "CLAUDE"
            {
                add(stem, ThemeCategory::Places, &mut entries);
            }
            for prefix in &folder_prefixes {
                if let Some(rest) = path.strip_prefix(prefix.as_str())
                    && let Some((folder, _)) = rest.split_once('/')
                    && folder != "archive"
                {
                    add(folder, ThemeCategory::Things, &mut entries);
                }
            }
        }
        for acronym in acronyms {
            let key = acronym.trim().to_ascii_lowercase();
            if key.len() >= 2 && seen.insert(key.clone()) {
                entries.push((key, acronym.trim().to_owned(), ThemeCategory::Things));
            }
        }
        Self {
            entries,
            stop_words: config.stop_words.clone(),
        }
    }

    pub fn is_person(&self, key: &str) -> bool {
        self.category(key) == ThemeCategory::People
    }

    /// The first known person named in a line, by position.
    pub fn first_person_in(&self, line: &str) -> Option<String> {
        let lower = normalize_key(line);
        let mut best: Option<(usize, &str)> = None;
        for (key, display, category) in &self.entries {
            if *category != ThemeCategory::People {
                continue;
            }
            if let Some(at) = find_word(&lower, key)
                && best.is_none_or(|(best_at, _)| at < best_at)
            {
                best = Some((at, display));
            }
        }
        best.map(|(_, display)| display.to_owned())
    }

    pub fn category(&self, key: &str) -> ThemeCategory {
        self.entries
            .iter()
            .find(|(entry_key, _, _)| entry_key == key)
            .map(|(_, _, category)| *category)
            .unwrap_or_default()
    }

    fn add_entity(&mut self, name: &str, category: ThemeCategory) {
        let Some(term) = make_term(name, &self.stop_words) else {
            return;
        };
        if let Some((_, _, existing)) = self.entries.iter_mut().find(|(key, _, _)| *key == term.key)
        {
            if category == ThemeCategory::People {
                *existing = category;
            }
        } else {
            self.entries.push((term.key, term.display, category));
        }
    }

    fn read_entities(&mut self, repo: &Path, paths: &BTreeSet<String>) -> Result<()> {
        for path in paths.iter().filter(|path| path.ends_with(".md")) {
            let text = match read_source(repo, path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).with_context(|| format!("reading {path}")),
            };
            self.entities_from_markdown(path, &text);
        }
        Ok(())
    }

    fn entities_from_markdown(&mut self, path: &str, text: &str) {
        // Meeting exports store participants in YAML lists, not the inline
        // prose labels handled below. Explicit participant lists also identify
        // people who are only named by their given name.
        for key in ["participants", "attendees", "speakers"] {
            for name in list_values(text, key) {
                self.add_entity(&name, ThemeCategory::People);
            }
        }
        for key in ["topics", "tags"] {
            for topic in list_values(text, key) {
                self.add_entity(&topic, ThemeCategory::Things);
            }
        }
        let stem = Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("");
        let stem_words = normalize_key(stem);
        for line in text.lines() {
            let plain = line
                .trim()
                .trim_start_matches(['#', '-', ' '])
                .replace("**", "");
            if let Some((label, names)) = plain.split_once(':') {
                let category = match normalize_key(label).as_str() {
                    "attendees" | "participants" | "speakers" | "interviewer" | "interviewers"
                    | "contact" | "contacts" | "owner" | "author" => Some(ThemeCategory::People),
                    "topic" | "topics" | "subject" | "tags" => Some(ThemeCategory::Things),
                    "location" | "venue" | "city" | "hotel" | "lodging" => {
                        Some(ThemeCategory::Places)
                    }
                    _ => None,
                };
                if let Some(category) = category {
                    for name in names
                        .split([',', ';'])
                        .flat_map(|name| name.split(" and "))
                        .flat_map(|name| name.split(" & "))
                    {
                        let name = name.split(['(', '—', '|']).next().unwrap_or("").trim();
                        if !name.starts_with('[')
                            && (category != ThemeCategory::People || is_person_name(name))
                        {
                            self.add_entity(name, category);
                        }
                    }
                }
            }
            if markdown_heading(line).is_some() && has_topic_wording(&plain) {
                self.add_entity(&plain, ThemeCategory::Things);
            }
            // Interview notes often identify a person in their heading and filename,
            // even when no dedicated people file exists.
            if line.starts_with('#') {
                let person_document = [
                    "call",
                    "interview",
                    "interviewer",
                    "meeting",
                    "prep",
                    "profile",
                ]
                .iter()
                .any(|word| contains_word(&stem_words, word));
                if !person_document {
                    continue;
                }
                let heading = plain.replace(" .. ", " — ").replace(" - ", " — ");
                for segment in heading.split(['—', '–', '|']) {
                    for name in person_name_variants(segment) {
                        let key = normalize_key(&name);
                        let matches_filename = key
                            .split_whitespace()
                            .any(|word| contains_word(&stem_words, word));
                        if matches_filename && !has_topic_wording(&name) {
                            self.add_entity(&name, ThemeCategory::People);
                        }
                    }
                }
            }
        }
    }
}

fn person_name_variants(text: &str) -> Vec<String> {
    let name = text
        .split(['(', ',', ':'])
        .next()
        .unwrap_or("")
        .trim()
        .replace(['“', '”'], "\"");
    let mut names = Vec::new();
    if let Some((given, rest)) = name.split_once('"')
        && let Some((nickname, family)) = rest.split_once('"')
    {
        names.push(format!("{} {}", given.trim(), family.trim()));
        names.push(format!("{} {}", nickname.trim(), family.trim()));
    } else {
        names.push(name);
    }
    names
        .into_iter()
        .filter(|name| is_person_name(name))
        .collect()
}

fn is_person_name(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    (2..=4).contains(&words.len()) && words.iter().all(|word| is_capitalized_word(word))
}

/// Capitalization alone is weak evidence: a repeated full name often looks
/// exactly like a project title. Explicit topics and configured projects can
/// use any spelling. For other candidates, prefer ordinary subject phrases.
fn has_topic_wording(display: &str) -> bool {
    if display.len() > MAX_TERM_CHARS * 4 || display.split_whitespace().count() > MAX_TERM_WORDS {
        return false;
    }
    const SUBJECT_WORDS: &[&str] = &[
        "accessibility",
        "acquisition",
        "architecture",
        "automation",
        "budget",
        "capacity",
        "compliance",
        "conversion",
        "costs",
        "design",
        "development",
        "discovery",
        "distribution",
        "education",
        "energy",
        "feedback",
        "funding",
        "growth",
        "hiring",
        "infrastructure",
        "integration",
        "launch",
        "learning",
        "logistics",
        "marketing",
        "migration",
        "onboarding",
        "operations",
        "performance",
        "planning",
        "policy",
        "pricing",
        "privacy",
        "problem",
        "process",
        "quality",
        "reliability",
        "research",
        "retention",
        "revenue",
        "risk",
        "roadmap",
        "rollout",
        "sales",
        "security",
        "strategy",
        "support",
        "testing",
        "workflow",
    ];
    const PARTICLES: &[&str] = &[
        "al", "and", "bin", "da", "das", "de", "del", "den", "der", "di", "dos", "du", "el", "for",
        "in", "la", "le", "of", "the", "van", "von", "y", "zu",
    ];
    display.split_whitespace().enumerate().any(|(index, word)| {
        let word = word.trim_matches(|c: char| !c.is_alphabetic());
        SUBJECT_WORDS.contains(&word.to_ascii_lowercase().as_str())
            || (index > 0
                && !word.is_empty()
                && word.chars().all(char::is_lowercase)
                && !PARTICLES.contains(&word))
    })
}

/// `jane-doe` → `Jane Doe`; `3Dprint` stays `3Dprint`.
fn title_case(stem: &str) -> String {
    stem.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first)
                    if part
                        .chars()
                        .skip(1)
                        .all(|c| c.is_lowercase() || c.is_ascii_digit()) =>
                {
                    first.to_uppercase().collect::<String>() + chars.as_str()
                }
                _ => part.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    find_word(haystack, needle).is_some()
}

fn find_word(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let mut start = 0;
    while let Some(found) = haystack[start..].find(needle) {
        let at = start + found;
        let end = at + needle.len();
        let before_ok = at == 0
            || !haystack[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric());
        let after_ok = end >= haystack.len()
            || !haystack[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric());
        if before_ok && after_ok {
            return Some(at);
        }
        start = end;
    }
    None
}

fn strip_token(token: &str) -> &str {
    token.trim_matches(|c: char| !(c.is_alphanumeric() || c == '&' || c == '\'' || c == '-'))
}

fn is_capitalized_word(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_uppercase() && chars.all(|c| c.is_alphanumeric() || c == '\'' || c == '-' || c == '&')
}

fn markdown_heading(line: &str) -> Option<&str> {
    line.trim_start()
        .strip_prefix('#')?
        .trim_start_matches('#')
        .strip_prefix(' ')
}

/// Candidate terms in one added line: bold spans, wiki links, vocabulary
/// hits, and capitalized runs of two to four words.
pub fn extract_terms(line: &str, vocabulary: &Vocabulary) -> Vec<Term> {
    let mut terms: Vec<Term> = Vec::new();
    let mut seen = HashSet::new();
    let stop_words = &vocabulary.stop_words;
    let mut push = |term: Option<Term>| {
        if let Some(term) = term
            && seen.insert(term.key.clone())
        {
            terms.push(term);
        }
    };
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") || trimmed.starts_with("---") {
        return terms;
    }

    if let Some(heading) = markdown_heading(trimmed) {
        push(make_term(heading.trim_matches('*'), stop_words));
    }
    let mut rest = line;
    while let Some(open) = rest.find("**") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("**") else {
            break;
        };
        push(make_term(&after[..close], stop_words));
        rest = &after[close + 2..];
    }

    let mut rest = line;
    while let Some(open) = rest.find("[[") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("]]") else {
            break;
        };
        let target = after[..close].split('|').next().unwrap_or("");
        let target = target.split('#').next().unwrap_or("");
        let target = target.rsplit('/').next().unwrap_or("");
        let target = target.strip_suffix(".md").unwrap_or(target);
        push(make_term(&title_case(target), stop_words));
        rest = &after[close + 2..];
    }

    let lower = line.to_ascii_lowercase();
    for (key, display, _) in &vocabulary.entries {
        if contains_word(&lower, key) {
            push(make_term(display, stop_words));
        }
    }

    let mut run: Vec<&str> = Vec::new();
    let flush = |run: &mut Vec<&str>, push: &mut dyn FnMut(Option<Term>)| {
        if run.len() >= 2 && run.len() <= MAX_RUN_WORDS {
            push(make_term(&run.join(" "), stop_words));
        }
        run.clear();
    };
    for token in line.split_whitespace() {
        let word = strip_token(token);
        let ends_sentence = token.ends_with(['.', ':', ',', ';', '!', '?']);
        if is_capitalized_word(word) && word.chars().count() >= 2 {
            run.push(word);
            if ends_sentence {
                flush(&mut run, &mut push);
            }
        } else {
            flush(&mut run, &mut push);
        }
    }
    flush(&mut run, &mut push);
    terms
}

pub fn excluded(path: &str, config: &BrainConfig) -> bool {
    let themes_prefix = format!("{}/", config.themes_dir.trim_end_matches('/'));
    if path.starts_with(&themes_prefix) {
        return true;
    }
    if config
        .exclude_prefixes
        .iter()
        .any(|prefix| path.starts_with(&format!("{}/", prefix.trim_end_matches('/'))))
    {
        return true;
    }
    for dir in &config.dated_exclude_dirs {
        if let Some(rest) = path.strip_prefix(&format!("{}/", dir.trim_end_matches('/'))) {
            let name = rest.rsplit('/').next().unwrap_or(rest);
            if looks_like_date(name) {
                return true;
            }
        }
    }
    false
}

fn looks_like_date(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.windows(10).any(|window| {
        window[4] == b'-'
            && window[7] == b'-'
            && window.iter().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    true
                } else {
                    b.is_ascii_digit()
                }
            })
    })
}

pub fn top_folder(path: &str) -> String {
    match path.split_once('/') {
        Some((folder, _)) => folder.to_owned(),
        None => "(root)".to_owned(),
    }
}

pub fn week_label(date: NaiveDate) -> String {
    let week = date.iso_week();
    format!("{}-W{:02}", week.year(), week.week())
}

/// The last `count` ISO weeks ending with the week of `today`.
pub fn recent_weeks(today: NaiveDate, count: usize) -> Vec<String> {
    (0..count)
        .rev()
        .map(|back| week_label(today - chrono::Duration::weeks(back as i64)))
        .collect()
}

pub fn month_label(date: NaiveDate) -> String {
    date.format("%Y-%m").to_string()
}

/// Every `YYYY-MM` from `first` through `today`, inclusive.
pub fn month_range(first: NaiveDate, today: NaiveDate) -> Vec<String> {
    let mut months = Vec::new();
    let (mut year, mut month) = (first.year(), first.month());
    let end = (today.year(), today.month());
    while (year, month) <= end {
        months.push(format!("{year}-{month:02}"));
        month += 1;
        if month > 12 {
            month = 1;
            year += 1;
        }
    }
    months
}

/// A term whose only sources are itineraries, rosters, and the like, or a
/// single file, is not a theme.
pub fn is_noise_source(files: &[String], noise_dirs: &[String]) -> bool {
    if files.len() <= 1 {
        return true;
    }
    let is_noise = |path: &str| {
        let path = path.strip_suffix(".md").unwrap_or(path);
        path.split('/')
            .any(|part| noise_dirs.iter().any(|dir| dir.eq_ignore_ascii_case(part)))
    };
    files.iter().all(|file| is_noise(file))
}

/// Mean of the last two weeks over the mean of the six before, plus the raw
/// sums so callers can apply support floors. `None` when the prior six
/// weeks are empty.
pub fn momentum(series: &[u32]) -> (Option<f64>, u32, u32) {
    let len = series.len();
    if len < 8 {
        return (None, 0, 0);
    }
    let recent: u32 = series[len - 2..].iter().sum();
    let prior: u32 = series[len - 8..len - 2].iter().sum();
    if prior == 0 {
        return (None, recent, prior);
    }
    let recent_mean = recent as f64 / 2.0;
    let prior_mean = prior as f64 / 6.0;
    (Some(recent_mean / prior_mean), recent, prior)
}

pub fn sparkline(series: &[u32]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = series.iter().copied().max().unwrap_or(0);
    series
        .iter()
        .map(|&value| {
            if value == 0 || max == 0 {
                BARS[0]
            } else {
                let level = ((value as f64 / max as f64) * 7.0).floor() as usize;
                BARS[level.clamp(1, 7)]
            }
        })
        .collect()
}

fn command(repo: &Path, program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(repo);
    let path = std::env::var("PATH").unwrap_or_default();
    cmd.env(
        "PATH",
        format!("/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:{path}"),
    );
    if std::env::var_os("DEVELOPER_DIR").is_none()
        && Path::new("/Library/Developer/CommandLineTools").is_dir()
    {
        cmd.env("DEVELOPER_DIR", "/Library/Developer/CommandLineTools");
    }
    cmd
}

/// Blocking on purpose: the pass only ever runs on the background executor.
#[allow(clippy::disallowed_methods)]
fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let output = command(repo, "git")
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .output()
        .with_context(|| format!("running git {}", args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        bail!(
            "`git {}` failed ({}): {stderr}",
            args.join(" "),
            output.status
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Git still reports tracked files that match a newly added ignore rule.
struct ThemeSources {
    paths: BTreeSet<String>,
    pins: bool,
    vocabulary: bool,
}

impl ThemeSources {
    fn load(repo: &Path, config: &BrainConfig) -> Result<Self> {
        let ignored = git(
            repo,
            &[
                "ls-files",
                "-z",
                "--cached",
                "--ignored",
                "--exclude-standard",
            ],
        )?;
        let ignored: HashSet<_> = ignored.split_terminator('\0').collect();
        let index = git(repo, &["ls-files", "--stage", "-z"])?;
        let tracked: BTreeSet<_> = index
            .split_terminator('\0')
            .filter_map(|entry| {
                let (metadata, path) = entry.split_once('\t')?;
                let regular = metadata.starts_with("100644 ") || metadata.starts_with("100755 ");
                (regular && metadata.ends_with(" 0") && !ignored.contains(path)).then_some(path)
            })
            .collect();
        // Curation takes effect as soon as the user saves it, before the next commit.
        let pins = config.themes_file(PINS_NAME);
        let vocabulary = config.themes_file(VOCABULARY_NAME);
        let untracked = git(
            repo,
            &[
                "--literal-pathspecs",
                "ls-files",
                "-z",
                "--others",
                "--exclude-standard",
                "--",
                &pins,
                &vocabulary,
            ],
        )?;
        let visible = |file: &str| {
            tracked.contains(file) || untracked.split_terminator('\0').any(|path| path == file)
        };
        Ok(Self {
            pins: visible(&pins),
            vocabulary: visible(&vocabulary),
            paths: tracked
                .into_iter()
                .filter(|path| {
                    path.ends_with(".md")
                        || config.vocabulary_folders.iter().any(|folder| {
                            path.strip_prefix(folder.trim_end_matches('/'))
                                .is_some_and(|rest| rest.starts_with('/'))
                        })
                })
                .filter(|path| !excluded(path, config))
                .map(str::to_owned)
                .collect(),
        })
    }

    fn fingerprint(&self) -> String {
        let mut hash = Sha256::new();
        hash.update([self.pins as u8, self.vocabulary as u8]);
        for path in &self.paths {
            hash.update(path.as_bytes());
            hash.update([0]);
        }
        format!("{:x}", hash.finalize())
    }
}

/// A tracked note can be replaced locally by a symlink into a personal folder.
fn read_source(repo: &Path, relative: &str) -> std::io::Result<String> {
    let path = repo.canonicalize()?.join(relative);
    if path.canonicalize()? != path {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    std::fs::read_to_string(path)
}

#[derive(Default)]
struct TermAgg {
    has_topic_evidence: bool,
    display: String,
    /// Votes per spelling, so "Growth Loops" wins over "GROWTH LOOPS".
    casings: HashMap<String, u32>,
    weeks: BTreeMap<String, u32>,
    months: BTreeMap<String, u32>,
    folders: HashMap<String, u32>,
    files: HashMap<String, u32>,
    people: HashMap<String, u32>,
    total: u32,
    category: ThemeCategory,
}

fn read_list_file(repo: &Path, relative: &str) -> Vec<String> {
    read_source(repo, relative)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- ").map(|s| s.trim().to_owned()))
        .filter(|entry| !entry.is_empty())
        .collect()
}

fn default_vocabulary() -> String {
    let mut text = String::from(
        "# Themes vocabulary\n\nAcronyms and short terms the signals pass counts as themes even \
         though they are not capitalized runs. One per line as `- TERM`. Matching is whole-word \
         and case-insensitive. Brainz reads this file and never rewrites it.\n\n",
    );
    for seed in VOCABULARY_SEEDS {
        text.push_str("- ");
        text.push_str(seed);
        text.push('\n');
    }
    text
}

fn default_pins() -> String {
    "# Themes pins\n\nHuman curation for the signals pass. The Themes tab in Brainz appends lines \
     here; editing by hand works too. The pass reads this file and never rewrites it. Hidden themes \
     stay in `signals.json`, they just stop rendering.\n\nOne line per rule, in these forms \
     (uncomment to use):\n\n<!-- - pin: acme -->\n<!-- - rename: pls => product-led sales -->\n\
     <!-- - merge: globex corp, globex inc => globex -->\n<!-- - hide: read -->\n"
        .to_owned()
}

fn top_weighted(map: &HashMap<String, u32>, limit: usize) -> Vec<Weighted> {
    let mut entries: Vec<Weighted> = map
        .iter()
        .map(|(name, weight)| Weighted {
            name: name.clone(),
            weight: *weight,
        })
        .collect();
    entries.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.name.cmp(&b.name)));
    entries.truncate(limit);
    entries
}

/// Proper nouns for a dictation vocabulary, people first: the people and
/// place files, every person named in notes, the companies and projects
/// under the vocabulary folders (spelled as their own index heading, since
/// a folder name cannot say "HuddleUp"), and the acronym allowlist.
pub fn dictation_vocabulary(repo: &Path) -> Result<Vec<String>> {
    let config = BrainConfig::load(repo);
    let sources = ThemeSources::load(repo, &config)?;
    let acronyms = if sources.vocabulary {
        read_list_file(repo, &config.themes_file(VOCABULARY_NAME))
    } else {
        Vec::new()
    };
    let tree = &sources.paths;
    let mut vocabulary = Vocabulary::from_tree(tree, &[], &config);
    vocabulary.read_entities(repo, tree)?;
    let mut terms: Vec<String> = vocabulary
        .entries
        .iter()
        .filter(|(_, _, category)| *category != ThemeCategory::Things)
        .map(|(_, display, _)| display.clone())
        .collect();
    for folder in &config.vocabulary_folders {
        let folder = folder.trim_matches('/');
        let mut stems: Vec<&str> = tree
            .iter()
            .filter_map(|path| path.strip_prefix(folder)?.strip_prefix('/'))
            .filter_map(|rest| rest.split_once('/').map(|(stem, _)| stem))
            .filter(|stem| *stem != "archive")
            .collect();
        stems.sort_unstable();
        stems.dedup();
        for stem in stems {
            let heading = ["CLAUDE.md", "README.md", "index.md"]
                .iter()
                .map(|name| format!("{folder}/{stem}/{name}"))
                .filter(|path| tree.contains(path))
                .find_map(|path| read_source(repo, &path).ok())
                .and_then(|text| index_heading(&text));
            if let Some(heading) = heading {
                terms.push(heading);
            }
        }
    }
    terms.extend(acronyms.iter().map(|acronym| acronym.trim().to_owned()));
    let mut seen = HashSet::new();
    Ok(terms
        .into_iter()
        .filter(|term| usable_for_dictation(term))
        .filter(|term| seen.insert(term.to_lowercase()))
        .collect())
}

/// The first `# Heading` of an index file, shortened to the name before any
/// " — ", " - ", ":" or "(" qualifier.
fn index_heading(text: &str) -> Option<String> {
    let heading = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("# "))?
        .trim();
    let name = heading
        .split([':', '('])
        .next()
        .unwrap_or(heading)
        .split(" — ")
        .next()
        .unwrap_or(heading)
        .split(" - ")
        .next()
        .unwrap_or(heading)
        .trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Words that mark an address, a meeting label, or a job title rather than
/// a name worth teaching a speech model.
const DICTATION_NOISE: &[&str] = &[
    "prep",
    "call",
    "intro",
    "interview",
    "template",
    "guide",
    "rehearsal",
    "research",
    "suite",
    "street",
    "blvd",
    "avenue",
    "building",
    "agency",
    "inn",
    "hotel",
    "manager",
    "partnership",
    "operations",
    "remote",
    "meet",
    "rewrite",
    "repositioning",
    "monthly",
    "weekly",
    "based",
    "rooted",
    "give",
];

/// A term a speech model could mangle and a person would want restored:
/// a capitalised name of one to three words, no digits, no address or
/// meeting-label words, nothing that reads as a sentence fragment.
fn usable_for_dictation(term: &str) -> bool {
    let words: Vec<&str> = term.split_whitespace().collect();
    let letters = term.chars().filter(|c| c.is_alphabetic()).count();
    let count = term.chars().count();
    if !(3..=40).contains(&count) || !(1..=3).contains(&words.len()) || letters < 3 {
        return false;
    }
    if term.chars().any(|c| c.is_ascii_digit())
        || term.contains(['/', '\\', '`', '*', '[', ']', '~', '(', ')', ':'])
    {
        return false;
    }
    if words
        .iter()
        .any(|word| DICTATION_NOISE.contains(&word.to_lowercase().trim_matches(['.', ','])))
    {
        return false;
    }
    // Every word is a name-shaped token: capitalised, at least two letters
    // (so "Adam L" and "Ben K" stay out), and no "Boston-rooted" compounds.
    words.iter().all(|word| {
        let word = word.trim_matches(['.', ',', '\'']);
        if word == "&" || word == "of" || word == "and" {
            return true;
        }
        let mut chars = word.chars();
        let first_upper = chars.next().is_some_and(char::is_uppercase);
        let enough = word.chars().filter(|c| c.is_alphabetic()).count() >= 2;
        let compound_lower = word
            .split('-')
            .skip(1)
            .any(|part| part.chars().next().is_some_and(char::is_lowercase));
        first_upper && enough && !compound_lower
    })
}

/// Runs the whole pass against the brain checkout at `repo` and writes the
/// output files. Returns the signals for immediate display.
pub fn run_pass(repo: &Path) -> Result<Signals> {
    let started = Instant::now();
    let config = BrainConfig::load(repo);
    let themes_dir = repo.join(config.themes_dir.trim_end_matches('/'));
    std::fs::create_dir_all(&themes_dir)
        .with_context(|| format!("creating {}", themes_dir.display()))?;
    let vocabulary_path = config.themes_path(repo, VOCABULARY_NAME);
    if !vocabulary_path.exists() {
        std::fs::write(&vocabulary_path, default_vocabulary())
            .with_context(|| format!("writing {}", vocabulary_path.display()))?;
    }
    let pins_path = config.themes_path(repo, PINS_NAME);
    if !pins_path.exists() {
        std::fs::write(&pins_path, default_pins())
            .with_context(|| format!("writing {}", pins_path.display()))?;
    }
    let sources = ThemeSources::load(repo, &config)?;
    let pins = if sources.pins {
        parse_pins(&read_source(repo, &config.themes_file(PINS_NAME)).unwrap_or_default())
    } else {
        Pins::default()
    };
    let acronyms = if sources.vocabulary {
        read_list_file(repo, &config.themes_file(VOCABULARY_NAME))
    } else {
        Vec::new()
    };

    let head = git(repo, &["rev-parse", "--short", "HEAD"])?
        .trim()
        .to_owned();
    let mut vocabulary = Vocabulary::from_tree(&sources.paths, &acronyms, &config);
    vocabulary.read_entities(repo, &sources.paths)?;

    let log = git(
        repo,
        &[
            "log",
            "--reverse",
            "--no-color",
            "--relative",
            "--dst-prefix=b/",
            "--date=short",
            "--format=%x01%H %ad",
            "-p",
            "--",
            "*.md",
        ],
    )?;

    let mut aggregates: HashMap<String, TermAgg> = HashMap::new();
    let mut commits = 0usize;
    let mut week = String::new();
    let mut month = String::new();
    let mut first_date: Option<NaiveDate> = None;
    let mut path = None;
    let mut in_diff_header = false;
    let mut commit_date = None;
    for line in log.lines() {
        if let Some(header) = line.strip_prefix('\u{1}') {
            commit_date = header
                .split_once(' ')
                .and_then(|(_, date)| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok());
            path = None;
            in_diff_header = false;
            continue;
        }
        if line.starts_with("diff --git ") {
            in_diff_header = true;
            path = None;
            continue;
        }
        if in_diff_header && let Some(file) = line.strip_prefix("+++ ") {
            in_diff_header = false;
            let file = git::blame::unquote_git_path(file.trim_end_matches('\t'));
            path = file
                .strip_prefix("b/")
                .and_then(|file| sources.paths.get(file));
            if path.is_some()
                && let Some(date) = commit_date.take()
            {
                commits += 1;
                week = week_label(date);
                month = month_label(date);
                first_date = Some(first_date.map_or(date, |first| first.min(date)));
            }
            continue;
        }
        let Some(file) = path else {
            continue;
        };
        if line.starts_with("+++") || !line.starts_with('+') {
            continue;
        }
        let added = &line[1..];
        // Open loops are tracked on their own; their words are not topics.
        if has_loop_marker(added) {
            continue;
        }
        let terms = extract_terms(added, &vocabulary);
        if terms.is_empty() {
            continue;
        }
        let people: Vec<String> = terms
            .iter()
            .filter(|term| vocabulary.is_person(&term.key))
            .map(|term| term.display.clone())
            .collect();
        let folder = top_folder(file);
        for term in &terms {
            let (key, display_override) = pins.canonical(&term.key);
            let agg = aggregates.entry(key).or_default();
            let category = vocabulary
                .entries
                .iter()
                .find(|(key, _, _)| key == &term.key)
                .map(|(_, _, category)| *category);
            if !agg.has_topic_evidence {
                agg.has_topic_evidence = category.is_some()
                    || display_override.is_some()
                    || has_topic_wording(&term.display);
            }
            let category = category.unwrap_or_default();
            match display_override {
                Some(display) => agg.display = display,
                None => *agg.casings.entry(term.display.clone()).or_default() += 1,
            }
            if category != ThemeCategory::Things {
                agg.category = category;
            }
            agg.total += 1;
            *agg.weeks.entry(week.clone()).or_default() += 1;
            *agg.months.entry(month.clone()).or_default() += 1;
            *agg.folders.entry(folder.clone()).or_default() += 1;
            *agg.files.entry(file.clone()).or_default() += 1;
            for person in &people {
                if normalize_key(person) != term.key {
                    *agg.people.entry(person.clone()).or_default() += 1;
                }
            }
        }
    }

    let today = Local::now().date_naive();
    let weeks = recent_weeks(today, config.window_weeks());
    let months = month_range(first_date.unwrap_or(today), today);
    let mut themes: Vec<Theme> = aggregates
        .into_iter()
        .filter(|(key, agg)| {
            if pins.is_pinned(key) {
                return true;
            }
            if !agg.has_topic_evidence || agg.total < MIN_WEIGHT || agg.weeks.len() < MIN_WEEKS {
                return false;
            }
            let files: Vec<String> = agg.files.keys().cloned().collect();
            if is_noise_source(&files, &config.themes.noise_dirs) {
                return false;
            }
            // People are shown inside the themes they appear in, never as a
            // theme of their own; only a pinned person still gets a row.
            if agg.category == ThemeCategory::People {
                return false;
            }
            true
        })
        .map(|(key, agg)| {
            let name = if agg.display.is_empty() {
                agg.casings
                    .iter()
                    .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                    .map(|(display, _)| display.clone())
                    .unwrap_or_else(|| key.clone())
            } else {
                agg.display.clone()
            };
            let series: Vec<u32> = weeks
                .iter()
                .map(|week| agg.weeks.get(week).copied().unwrap_or(0))
                .collect();
            let (momentum, recent, prior) = momentum(&series);
            let month_series: Vec<u32> = months
                .iter()
                .map(|month| agg.months.get(month).copied().unwrap_or(0))
                .collect();
            Theme {
                months: month_series,
                pinned: pins.is_pinned(&key),
                hidden: pins.is_hidden(&key),
                name,
                category: agg.category,
                total: agg.total,
                weeks_active: agg.weeks.len(),
                is_new: prior == 0 && recent >= NEW_SUPPORT,
                momentum,
                recent,
                prior,
                folders: top_weighted(&agg.folders, TOP_LIMIT),
                files: top_weighted(&agg.files, TOP_LIMIT),
                people: top_weighted(&agg.people, TOP_LIMIT),
                series,
                id: key,
            }
        })
        .collect();
    themes.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.id.cmp(&b.id)));

    let (rising, fresh, fading) = ranked_themes(&themes, ThemeFilters::default());

    let threads = find_threads(repo, &themes);
    let open_loop_counts = open_loop_counts(repo, &sources.paths)?;
    let open_loops = collect_open_loops(repo, &sources.paths, &vocabulary, today)?;

    let signals = Signals {
        schema: SCHEMA,
        source_fingerprint: sources.fingerprint(),
        generated_at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        commit: head,
        commits,
        weeks,
        months,
        themes,
        threads,
        open_loops,
        open_loop_counts,
        rising,
        fresh,
        fading,
        run_ms: started.elapsed().as_millis() as u64,
    };

    anyhow::ensure!(
        source_fingerprint(repo, &config)? == signals.source_fingerprint,
        "The brain's shared files changed during the themes pass. Refresh themes to try again."
    );
    let signals_path = config.themes_path(repo, SIGNALS_NAME);
    let json = serde_json::to_string_pretty(&signals).context("serializing signals")?;
    write_themes_md(repo, &config, &signals)?;
    std::fs::write(&signals_path, json + "\n")
        .with_context(|| format!("writing {}", signals_path.display()))?;
    Ok(signals)
}

pub fn ranked_themes(
    themes: &[Theme],
    filters: ThemeFilters,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let visible = || {
        themes
            .iter()
            .filter(|theme| !theme.hidden && filters.includes(theme.category))
    };
    let mut rising: Vec<&Theme> = visible()
        .filter(|theme| {
            theme.recent >= MOMENTUM_SUPPORT && theme.momentum.is_some_and(|m| m >= RISING_MIN)
        })
        .collect();
    // Rank by attention gained (recent weekly mean minus prior weekly mean),
    // not by ratio: a ratio makes anything with a near-zero prior look huge.
    let gain = |theme: &Theme| theme.recent as f64 / 2.0 - theme.prior as f64 / 6.0;
    rising.sort_by(|a, b| {
        gain(b)
            .partial_cmp(&gain(a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.recent.cmp(&a.recent))
    });
    let rising: Vec<String> = rising
        .iter()
        .take(LIST_LIMIT)
        .map(|t| t.id.clone())
        .collect();
    let mut fresh: Vec<&Theme> = visible().filter(|theme| theme.is_new).collect();
    fresh.sort_by(|a, b| b.recent.cmp(&a.recent).then_with(|| a.id.cmp(&b.id)));
    let fresh: Vec<String> = fresh
        .iter()
        .take(LIST_LIMIT)
        .map(|t| t.id.clone())
        .collect();
    let mut fading: Vec<&Theme> = visible()
        .filter(|theme| {
            theme.prior >= FADING_PRIOR_MIN && theme.momentum.is_some_and(|m| m <= FADING_MAX)
        })
        .collect();
    fading.sort_by(|a, b| {
        gain(a)
            .partial_cmp(&gain(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.prior.cmp(&a.prior))
    });
    let fading: Vec<String> = fading
        .iter()
        .take(LIST_LIMIT)
        .map(|t| t.id.clone())
        .collect();

    (rising, fresh, fading)
}

/// Themes that live in three or more top-level folders, with a check for
/// whether the top file in each folder links to the top file in the others.
fn find_threads(repo: &Path, themes: &[Theme]) -> Vec<Thread> {
    let mut threads = Vec::new();
    for theme in themes
        .iter()
        .filter(|theme| !theme.hidden && theme.total >= THREAD_MIN_TOTAL)
    {
        let folders: Vec<&Weighted> = theme
            .folders
            .iter()
            .filter(|folder| folder.name != "(root)" && folder.name != ".claude")
            .collect();
        if folders.len() < 3 {
            continue;
        }
        let top_file = |folder: &str| -> Option<String> {
            theme
                .files
                .iter()
                .find(|file| top_folder(&file.name) == folder)
                .map(|file| file.name.clone())
        };
        let mut links = Vec::new();
        for (i, from) in folders.iter().enumerate() {
            for to in folders.iter().skip(i + 1) {
                let (Some(from_file), Some(to_file)) = (top_file(&from.name), top_file(&to.name))
                else {
                    continue;
                };
                let linked = file_links_to(repo, &from_file, &to_file)
                    || file_links_to(repo, &to_file, &from_file);
                links.push(LinkCheck {
                    from: from.name.clone(),
                    from_file,
                    to: to.name.clone(),
                    to_file,
                    linked,
                });
            }
        }
        threads.push(Thread {
            theme: theme.id.clone(),
            folders: folders.iter().map(|folder| folder.name.clone()).collect(),
            links,
        });
    }
    threads.sort_by_key(|thread| std::cmp::Reverse(thread.folders.len()));
    threads.truncate(THREAD_LIMIT);
    threads
}

fn file_links_to(repo: &Path, from: &str, to: &str) -> bool {
    let Ok(text) = read_source(repo, from) else {
        return false;
    };
    let stem = to.rsplit('/').next().unwrap_or(to);
    let stem = stem.strip_suffix(".md").unwrap_or(stem);
    text.contains(to) || text.contains(&format!("[[{stem}")) || text.contains(&format!("[[{to}"))
}

/// `git blame` dates for every line of `file` at HEAD, by one-based line.
fn blame_dates(repo: &Path, file: &str) -> HashMap<u32, NaiveDate> {
    let mut dates = HashMap::new();
    let Ok(output) = git(repo, &["blame", "--porcelain", "HEAD", "--", file]) else {
        return dates;
    };
    let mut commit_dates: HashMap<String, NaiveDate> = HashMap::new();
    let mut current: Option<(String, u32)> = None;
    for line in output.lines() {
        if let Some(time) = line.strip_prefix("author-time ")
            && let Some((sha, _)) = &current
            && let Ok(epoch) = time.trim().parse::<i64>()
            && let Some(date) = chrono::DateTime::from_timestamp(epoch, 0)
        {
            commit_dates.insert(sha.clone(), date.date_naive());
            continue;
        }
        if line.starts_with('\t')
            || line.contains(' ') && !line.chars().next().is_some_and(|c| c.is_ascii_hexdigit())
        {
            continue;
        }
        let mut parts = line.split(' ');
        if let (Some(sha), Some(_), Some(final_line)) = (parts.next(), parts.next(), parts.next())
            && sha.len() == 40
            && let Ok(final_line) = final_line.parse::<u32>()
        {
            current = Some((sha.to_owned(), final_line));
            if let Some(date) = commit_dates.get(sha) {
                dates.insert(final_line, *date);
            }
        }
    }
    // Header blocks name a commit before its author-time, so fill in the
    // lines that were seen before their commit's date arrived.
    if let Ok(output) = git(repo, &["blame", "--porcelain", "HEAD", "--", file]) {
        for line in output.lines() {
            let mut parts = line.split(' ');
            if let (Some(sha), Some(_), Some(final_line)) =
                (parts.next(), parts.next(), parts.next())
                && sha.len() == 40
                && sha.chars().all(|c| c.is_ascii_hexdigit())
                && let Ok(final_line) = final_line.parse::<u32>()
                && let Some(date) = commit_dates.get(sha)
            {
                dates.entry(final_line).or_insert(*date);
            }
        }
    }
    dates
}

/// A line is an open loop only when its ⏳ or ⏰ is the first thing on it
/// (after a list bullet, quote mark, ordinal, or one bold label), and the
/// line is not already closed with ✅ or 🟢. A sentence that merely mentions
/// the glyph, a heading, a table row, or a legend is not a loop to chase.
/// Returns the marker and the text after it.
pub fn loop_line(text: &str) -> Option<(&'static str, String)> {
    let text = text.trim();
    if text.starts_with('#') || text.starts_with('|') {
        return None;
    }
    if text.contains('✅') || text.contains('🟢') {
        return None;
    }
    // List bullets and quote marks, but not the `**` of a bold label.
    let mut rest = text;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t', '>']);
        let next = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .unwrap_or(trimmed);
        if next == rest {
            break;
        }
        rest = next;
    }
    // "3. " or "3) " ordinals.
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0
        && let Some(after) = rest[digits..].strip_prefix(['.', ')'])
    {
        rest = after.trim_start();
    }
    // One bold label such as "**Status:**" or "**Next:**".
    if let Some(after) = rest.strip_prefix("**")
        && let Some(end) = after.find("**")
        && !after[..end].contains(LOOP_MARKERS)
    {
        rest = after[end + 2..].trim_start_matches([':', ' ']);
    }
    let marker = if rest.starts_with('⏰') {
        "⏰"
    } else if rest.starts_with('⏳') {
        "⏳"
    } else {
        return None;
    };
    let clean = rest[marker.len()..]
        .trim_start_matches(['\u{fe0f}', ' ', ':', '-'])
        .trim()
        .to_owned();
    if clean.is_empty() {
        return None;
    }
    Some((marker, clean))
}

/// Every ⏳ and ⏰ line in the brain at HEAD, with when it was written.
fn collect_open_loops(
    repo: &Path,
    paths: &BTreeSet<String>,
    vocabulary: &Vocabulary,
    today: NaiveDate,
) -> Result<Vec<OpenLoop>> {
    let grep = git(
        repo,
        &[
            "grep", "--null", "-n", "-e", "⏳", "-e", "⏰", "HEAD", "--", "*.md",
        ],
    )
    .unwrap_or_default();
    let mut by_file: BTreeMap<String, Vec<(u32, &'static str, String)>> = BTreeMap::new();
    let mut records = grep.as_str();
    while let Some((file, rest)) = records.split_once('\0') {
        let Some((number, rest)) = rest.split_once('\0') else {
            break;
        };
        let Some((text, remaining)) = rest.split_once('\n') else {
            break;
        };
        records = remaining;
        let Some(file) = file.strip_prefix("HEAD:") else {
            continue;
        };
        let Ok(number) = number.parse::<u32>() else {
            continue;
        };
        if !paths.contains(file) {
            continue;
        }
        let Some((marker, clean)) = loop_line(text) else {
            continue;
        };
        by_file
            .entry(file.to_owned())
            .or_default()
            .push((number, marker, clean));
    }
    let mut loops = Vec::new();
    for (file, lines) in by_file {
        let dates = blame_dates(repo, &file);
        for (number, marker, clean) in lines {
            let first_seen = dates
                .get(&number)
                .copied()
                .unwrap_or(today)
                .format("%Y-%m-%d")
                .to_string();
            loops.push(OpenLoop {
                counterparty: vocabulary.first_person_in(&clean),
                folder: top_folder(&file),
                marker: marker.to_owned(),
                first_seen,
                text: clean,
                line: number,
                file: file.clone(),
            });
        }
    }
    loops.sort_by(|a, b| {
        a.first_seen
            .cmp(&b.first_seen)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    Ok(loops)
}

fn open_loop_counts(repo: &Path, paths: &BTreeSet<String>) -> Result<Vec<OpenLoopCounts>> {
    let mut by_folder: BTreeMap<String, OpenLoopCounts> = BTreeMap::new();
    let mut count_at = |revision: Option<&str>| -> Result<()> {
        let mut args = vec!["grep", "--null", "-c", "-e", "⏳", "-e", "⏰"];
        args.extend(revision);
        args.extend(["--", "*.md"]);
        let counts = git(repo, &args).unwrap_or_default();
        let mut records = counts.as_str();
        while let Some((path, rest)) = records.split_once('\0') {
            let Some((count, remaining)) = rest.split_once('\n') else {
                break;
            };
            records = remaining;
            let path = match revision {
                Some(rev) => path
                    .strip_prefix(rev)
                    .and_then(|rest| rest.strip_prefix(':')),
                None => Some(path),
            };
            if let Some(path) = path
                && paths.contains(path)
            {
                let folder = top_folder(path);
                let counts = by_folder
                    .entry(folder.clone())
                    .or_insert_with(|| OpenLoopCounts {
                        folder,
                        ..Default::default()
                    });
                let count = count.parse::<u32>()?;
                if revision.is_some() {
                    counts.week_ago += count;
                } else {
                    counts.now += count;
                }
            }
        }
        Ok(())
    };
    count_at(None)?;
    let week_ago_rev = git(repo, &["rev-list", "-1", "--before=7 days ago", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_owned();
    if !week_ago_rev.is_empty() {
        count_at(Some(&week_ago_rev))?;
    }
    Ok(by_folder.into_values().collect())
}

pub fn momentum_label(theme: &Theme) -> String {
    if theme.is_new {
        "new".to_owned()
    } else if let Some(momentum) = theme.momentum {
        if momentum >= MOMENTUM_CAP {
            format!("x{MOMENTUM_CAP:.0}+")
        } else {
            format!("x{momentum:.1}")
        }
    } else {
        "quiet".to_owned()
    }
}

fn render_generated(signals: &Signals, config: &BrainConfig) -> String {
    let theme_by_id: HashMap<&str, &Theme> = signals
        .themes
        .iter()
        .map(|theme| (theme.id.as_str(), theme))
        .collect();
    let today = NaiveDate::parse_from_str(signals.generated_at.get(..10).unwrap_or(""), "%Y-%m-%d")
        .unwrap_or_else(|_| Local::now().date_naive());
    let mut out = String::new();
    out.push_str(&format!(
        "> **Status {}:** signals pass ran at {} on commit `{}` over {} commits in {:.1}s; {} themes, {} threads. Open loops: {}.\n\n",
        signals.generated_at.get(..10).unwrap_or(""),
        signals.generated_at.get(11..).unwrap_or(""),
        signals.commit,
        signals.commits,
        signals.run_ms as f64 / 1000.0,
        signals.themes.iter().filter(|t| !t.hidden).count(),
        signals.threads.len(),
        open_loops_summary(&signals.open_loops, &config.owner_label(), today),
    ));
    let weeks_heading = format!("{} weeks", signals.weeks.len());
    let table = |ids: &[String], out: &mut String| {
        out.push_str(&format!(
            "| Theme | {weeks_heading} | Momentum | Folders |\n|---|---|---|---|\n"
        ));
        for id in ids {
            let Some(theme) = theme_by_id.get(id.as_str()) else {
                continue;
            };
            let folders = theme
                .folders
                .iter()
                .map(|folder| folder.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "| {} | `{}` | {} | {} |\n",
                theme.name,
                sparkline(&theme.series),
                momentum_label(theme),
                folders
            ));
        }
        if ids.is_empty() {
            out.push_str("| (none) | | | |\n");
        }
    };
    out.push_str("## Rising\n\n");
    table(&signals.rising, &mut out);
    out.push_str("\n## New\n\n");
    table(&signals.fresh, &mut out);
    out.push_str("\n## Fading\n\n");
    table(&signals.fading, &mut out);
    out.push_str("\n## Threads\n\n");
    if signals.threads.is_empty() {
        out.push_str("No theme spans three or more folders yet.\n");
    }
    for thread in &signals.threads {
        let name = theme_by_id
            .get(thread.theme.as_str())
            .map(|theme| theme.name.as_str())
            .unwrap_or(thread.theme.as_str());
        out.push_str(&format!("- **{}** .. {}.", name, thread.folders.join(", ")));
        let gaps: Vec<String> = thread
            .links
            .iter()
            .filter(|link| !link.linked)
            .map(|link| format!("`{}` and `{}` do not link", link.from_file, link.to_file))
            .collect();
        if gaps.is_empty() {
            out.push_str(" All folders link.\n");
        } else {
            out.push_str(&format!(" Gaps: {}.\n", gaps.join("; ")));
        }
    }
    out.push_str("\n## Open loops\n\n| Folder | Now | 7 days ago | Change |\n|---|---|---|---|\n");
    for loops in &signals.open_loop_counts {
        let delta = loops.now as i64 - loops.week_ago as i64;
        out.push_str(&format!(
            "| {} | {} | {} | {:+} |\n",
            loops.folder, loops.now, loops.week_ago, delta
        ));
    }
    let owner = config.owner_label();
    for (heading, owed) in [
        (format!("Owed by {owner}"), true),
        ("Waiting on others".to_owned(), false),
    ] {
        let group: Vec<&OpenLoop> = signals
            .open_loops
            .iter()
            .filter(|l| l.owed_by_owner() == owed)
            .collect();
        out.push_str(&format!("\n{heading} ({}), oldest first:\n\n", group.len()));
        for l in group {
            let who = l
                .counterparty
                .as_deref()
                .map(|who| format!(" .. {who}"))
                .unwrap_or_default();
            out.push_str(&format!(
                "- {} days{who} .. `{}:{}` .. {}\n",
                l.age_days(today),
                l.file,
                l.line,
                l.text.replace('|', "/")
            ));
        }
    }
    out.push_str("\n## Pinned\n\n");
    let pinned: Vec<String> = signals
        .themes
        .iter()
        .filter(|theme| theme.pinned && !theme.hidden)
        .map(|theme| theme.id.clone())
        .collect();
    table(&pinned, &mut out);
    out
}

fn write_themes_md(repo: &Path, config: &BrainConfig, signals: &Signals) -> Result<()> {
    let path = config.themes_path(repo, THEMES_NAME);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let narrative = existing
        .split_once(NARRATIVE_START)
        .and_then(|(_, rest)| rest.split_once(NARRATIVE_END))
        .map(|(narrative, _)| narrative.trim().to_owned())
        .unwrap_or_default();
    let narrative = if narrative.is_empty() {
        "_No narrative yet. Point your narrative bot at the prompt file in this folder._".to_owned()
    } else {
        narrative
    };
    let text = format!(
        "# Themes\n\nWhat the brain has been about, computed from git history by Brainz. The \
         generated block is overwritten by every signals pass and is never hand-edited; the \
         narrative block is written by your narrative bot from its prompt file. Curation lives in \
         `pins.md`. See `CLAUDE.md` in this folder.\n\n{GENERATED_START}\n{}\n{GENERATED_END}\n\n\
         {NARRATIVE_START}\n{narrative}\n{NARRATIVE_END}\n",
        render_generated(signals, config).trim_end()
    );
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

pub(super) fn source_fingerprint(repo: &Path, config: &BrainConfig) -> Result<String> {
    Ok(ThemeSources::load(repo, config)?.fingerprint())
}

pub fn load_signals(repo: &Path, config: &BrainConfig) -> Result<Signals> {
    let (signals, current) = load_signals_even_if_stale(repo, config)?;
    anyhow::ensure!(current, "Theme sources have changed. Refreshing themes.");
    Ok(signals)
}

/// The saved signals, and whether they still match the brain. Out-of-date
/// signals from the same schema are still worth showing while a fresh pass
/// runs, instead of a blank page.
pub fn load_signals_even_if_stale(repo: &Path, config: &BrainConfig) -> Result<(Signals, bool)> {
    let path = config.themes_path(repo, SIGNALS_NAME);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let signals: Signals =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    anyhow::ensure!(
        signals.schema == SCHEMA,
        "Themes were saved by another Brainz version."
    );
    let current = signals.source_fingerprint == source_fingerprint(repo, config)?;
    Ok((signals, current))
}

/// The bot-written narrative block of `themes.md`, if any.
pub fn load_narrative(repo: &Path, config: &BrainConfig) -> Option<String> {
    let text = std::fs::read_to_string(config.themes_path(repo, THEMES_NAME)).ok()?;
    let (_, rest) = text.split_once(NARRATIVE_START)?;
    let (narrative, _) = rest.split_once(NARRATIVE_END)?;
    let narrative = narrative.trim();
    (!narrative.is_empty()).then(|| narrative.to_owned())
}

/// Appends one curation line to `pins.md` (creating the file if needed).
pub fn append_pin(repo: &Path, config: &BrainConfig, line: &str) -> Result<()> {
    let path = config.themes_path(repo, PINS_NAME);
    let mut text = if path.exists() {
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?
    } else {
        std::fs::create_dir_all(repo.join(config.themes_dir.trim_end_matches('/')))?;
        default_pins()
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line.trim());
    text.push('\n');
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Drops a `- pin: x` line so unpinning is symmetrical with pinning.
pub fn remove_pin_line(repo: &Path, config: &BrainConfig, line: &str) -> Result<()> {
    let path = config.themes_path(repo, PINS_NAME);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let wanted = line.trim();
    let kept: Vec<&str> = text.lines().filter(|l| l.trim() != wanted).collect();
    let mut output = kept.join("\n");
    output.push('\n');
    std::fs::write(&path, output).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

pub fn signals_age(repo: &Path, config: &BrainConfig) -> Option<std::time::Duration> {
    signals_modified(repo, config)?.elapsed().ok()
}

pub fn signals_modified(repo: &Path, config: &BrainConfig) -> Option<std::time::SystemTime> {
    std::fs::metadata(config.themes_path(repo, SIGNALS_NAME))
        .ok()?
        .modified()
        .ok()
}

pub fn repo_path(repo: &Path, relative: &str) -> PathBuf {
    repo.join(relative)
}

/// `companies/acme/CLAUDE.md` → `acme / CLAUDE`.
pub fn file_label(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or(path);
    let file = file.strip_suffix(".md").unwrap_or(file);
    match parts.next() {
        Some(parent) => format!("{parent} / {file}"),
        None => file.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_participants_are_people_and_speaker_labels_are_not_topics() {
        let mut vocabulary = Vocabulary::default();
        vocabulary.entities_from_markdown("meetings/session.md", "---\nparticipants:\n  - Ada Lovelace\n  - Grace\n  - Speaker 2\n  - Speaker Unclear\n---\n# Product Strategy\n");
        assert_eq!(vocabulary.category("ada lovelace"), ThemeCategory::People);
        assert_eq!(vocabulary.category("grace"), ThemeCategory::People);
        assert_eq!(
            vocabulary.category("product strategy"),
            ThemeCategory::Things
        );
        for label in [
            "Speaker 2",
            "Speaker Unclear",
            "Unknown Speaker",
            "Speaker 123",
        ] {
            assert!(
                extract_terms(&format!("**{label}**"), &vocabulary).is_empty(),
                "{label}"
            );
        }
        let terms = extract_terms(
            "**Speaker 2:** Discuss **Product Strategy** and **Speaker Recognition**.",
            &vocabulary,
        );
        assert!(terms.iter().any(|term| term.key == "product strategy"));
        assert!(terms.iter().any(|term| term.key == "speaker recognition"));
        assert!(!terms.iter().any(|term| is_speaker_placeholder(&term.key)));
    }

    #[test]
    fn index_headings_drop_qualifiers_and_dictation_filter_keeps_names() {
        assert_eq!(
            index_heading("---\nx: 1\n---\n# HuddleUp — youth sports app\n").as_deref(),
            Some("HuddleUp")
        );
        assert_eq!(
            index_heading("# Acme (client): notes\n").as_deref(),
            Some("Acme")
        );
        assert!(index_heading("no heading\n").is_none());
        assert!(usable_for_dictation("Grace Hopper"));
        assert!(usable_for_dictation("Course & Cloth"));
        assert!(usable_for_dictation("PLG"));
        assert!(usable_for_dictation("Hilmar Geir Eiðsson"));
        assert!(!usable_for_dictation("meeting"));
        assert!(!usable_for_dictation("A/B"));
        assert!(!usable_for_dictation("Adam L"));
        assert!(!usable_for_dictation("Suite 300"));
        assert!(!usable_for_dictation("Boston-rooted"));
        assert!(!usable_for_dictation("Recruiter Intro Call Prep"));
        assert!(!usable_for_dictation("SF ~monthly"));
        assert!(!usable_for_dictation("One Two Three Four"));
    }

    #[test]
    fn categories_use_profiles_places_and_contextual_names() {
        let mut vocabulary = Vocabulary::from_tree(
            &[
                "people/ada-lovelace.md".into(),
                "places/new-york.md".into(),
                "companies/acme/notes.md".into(),
            ],
            &[],
            &BrainConfig::default(),
        );
        vocabulary.entities_from_markdown("interviews/grace-call-prep.md", "# Grace Hopper — peer call\n**Attendees:** Grace Hopper, Alan Turing (Director)\n**Location:** London\n");
        vocabulary.entities_from_markdown(
            "projects/strategy.md",
            "# Cold Start Problem\n**Product Led Sales** is a topic.\n",
        );
        vocabulary.entities_from_markdown("meetings/lovelace-call-prep.md", "# Prep .. Augusta \"Ada\" Lovelace (Director)\nLocation: Acme\nHotel: River Inn & Suites East\n");
        for name in [
            "ada lovelace",
            "augusta lovelace",
            "grace hopper",
            "alan turing",
        ] {
            assert_eq!(vocabulary.category(name), ThemeCategory::People, "{name}");
        }
        for name in ["new york", "london", "river inn", "suites east"] {
            assert_eq!(vocabulary.category(name), ThemeCategory::Places, "{name}");
        }
        assert_eq!(
            vocabulary.category("cold start problem"),
            ThemeCategory::Things
        );
        assert_eq!(
            vocabulary.category("product led sales"),
            ThemeCategory::Things
        );
        assert_eq!(vocabulary.category("acme"), ThemeCategory::Things);
    }

    #[test]
    fn filters_apply_before_ranking_limit_and_can_show_entities() {
        let mut themes: Vec<Theme> = (0..12)
            .map(|index| Theme {
                id: format!("person {index}"),
                category: ThemeCategory::People,
                recent: 100,
                prior: 10,
                momentum: Some(30.),
                ..Theme::default()
            })
            .collect();
        themes.push(Theme {
            id: "topic".into(),
            recent: 10,
            prior: 10,
            momentum: Some(3.),
            ..Theme::default()
        });
        themes.push(Theme {
            id: "place".into(),
            category: ThemeCategory::Places,
            recent: 10,
            prior: 10,
            momentum: Some(3.),
            ..Theme::default()
        });
        let (rising, _, _) = ranked_themes(&themes, ThemeFilters::default());
        assert_eq!(rising, ["topic"]);
        let (rising, _, _) = ranked_themes(
            &themes,
            ThemeFilters {
                people: true,
                places: false,
                things: false,
            },
        );
        assert_eq!(rising.len(), LIST_LIMIT);
        assert!(rising.iter().all(|id| id.starts_with("person")));
        let (rising, _, _) = ranked_themes(
            &themes,
            ThemeFilters {
                people: false,
                places: true,
                things: false,
            },
        );
        assert_eq!(rising, ["place"]);
        assert_eq!(
            serde_json::from_str::<ThemeFilters>("{}").unwrap(),
            ThemeFilters::default()
        );
    }

    fn vocab() -> Vocabulary {
        Vocabulary::from_tree(
            &[
                "people/ada-lovelace.md".into(),
                "people/CLAUDE.md".into(),
                "companies/acme/notes.md".into(),
                "companies/archive/old.md".into(),
                "projects/Some-App/CLAUDE.md".into(),
            ],
            &["PLS".into(), "MCP".into()],
            &BrainConfig {
                stop_words: vec!["jane".into()],
                ..BrainConfig::default()
            },
        )
    }

    #[test]
    fn extracts_bold_wiki_vocabulary_and_capitalized_runs() {
        let terms = extract_terms(
            "**Cold Start Problem** with [[acme/roster|the roster]] and pls for Ada Lovelace at Globex Inc.",
            &vocab(),
        );
        let keys: Vec<&str> = terms.iter().map(|t| t.key.as_str()).collect();
        assert!(keys.contains(&"cold start problem"), "{keys:?}");
        assert!(keys.contains(&"roster"), "{keys:?}");
        assert!(keys.contains(&"pls"), "{keys:?}");
        assert!(keys.contains(&"ada lovelace"), "{keys:?}");
        assert!(keys.contains(&"globex inc"), "{keys:?}");
        assert!(keys.contains(&"acme"), "{keys:?}");
        assert!(!keys.contains(&"archive"));
    }

    #[test]
    fn stoplist_drops_noise_words() {
        let terms = extract_terms(
            "Status Next Jane Doe met The Team on Monday Morning; **Read** this.",
            &vocab(),
        );
        let keys: Vec<&str> = terms.iter().map(|t| t.key.as_str()).collect();
        assert!(!keys.iter().any(|k| k.contains("jane")), "{keys:?}");
        assert!(!keys.iter().any(|k| k.contains("status")), "{keys:?}");
        assert!(!keys.iter().any(|k| k.contains("monday")), "{keys:?}");
        assert!(!keys.contains(&"read"), "{keys:?}");
    }

    #[test]
    fn dates_times_identifiers_and_sentences_are_not_terms() {
        let terms = extract_terms(
            "**Fri 2026-09-25 1:00pm ET** and **calories_kcal** and **calendar personal wins over the email where they disagree** but **Cold Start**",
            &vocab(),
        );
        let keys: Vec<&str> = terms.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, vec!["cold start"], "{keys:?}");
    }

    #[test]
    fn vocabulary_matches_whole_words_only() {
        let terms = extract_terms("please pulse the mcps and mcp server", &vocab());
        let keys: Vec<&str> = terms.iter().map(|t| t.key.as_str()).collect();
        assert!(!keys.contains(&"pls"), "{keys:?}");
        assert!(keys.contains(&"mcp"), "{keys:?}");
    }

    #[test]
    fn parses_pins_forms_and_ignores_comments() {
        let pins = parse_pins(
            "# Pins\n<!-- - pin: ignored -->\n- pin: Acme\n- rename: pls => product-led sales\n- merge: globex corp, Globex Inc => globex\n- hide: read\n- bogus: x\n",
        );
        assert_eq!(pins.pin, vec!["acme"]);
        assert_eq!(
            pins.rename,
            vec![("pls".to_owned(), "product-led sales".to_owned())]
        );
        assert_eq!(
            pins.merge,
            vec![(
                vec!["globex corp".to_owned(), "globex inc".to_owned()],
                "globex".to_owned()
            )]
        );
        assert_eq!(pins.hide, vec!["read"]);
        assert_eq!(pins.canonical("pls").0, "product-led sales");
        assert_eq!(pins.canonical("globex corp").0, "globex");
        assert_eq!(pins.canonical("other").0, "other");
    }

    #[test]
    fn momentum_compares_last_two_weeks_to_prior_six() {
        let series = [0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 3, 3];
        let (m, recent, prior) = momentum(&series);
        assert_eq!(recent, 6);
        assert_eq!(prior, 6);
        assert!((m.unwrap() - 3.0).abs() < 1e-9);
        let quiet = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4];
        assert_eq!(momentum(&quiet).0, None);
        let fading = [0, 0, 0, 0, 4, 4, 4, 4, 4, 4, 0, 1];
        assert!(momentum(&fading).0.unwrap() < FADING_MAX);
    }

    #[test]
    fn sparkline_scales_to_series_max() {
        assert_eq!(sparkline(&[0, 4, 8]), "▁▄█");
        assert_eq!(sparkline(&[0, 0]), "▁▁");
    }

    #[test]
    fn exclusions_cover_themes_reports_and_dated_health_files() {
        let config = BrainConfig {
            themes_dir: "ops/themes".into(),
            exclude_prefixes: vec![".claude/reports".into()],
            dated_exclude_dirs: vec!["health".into()],
            ..BrainConfig::default()
        };
        assert!(excluded("ops/themes/signals.json", &config));
        assert!(excluded(".claude/reports/2026-09-21.md", &config));
        assert!(excluded("health/2026-09-21.md", &config));
        assert!(excluded("health/whoop/sleep-2026-09-21.md", &config));
        assert!(!excluded("health/rolling-summary.md", &config));
        assert!(!excluded("ops/desk/TODO.md", &config));
        let custom = BrainConfig {
            themes_dir: "meta/themes".into(),
            exclude_prefixes: vec!["archive".into()],
            dated_exclude_dirs: vec![],
            ..BrainConfig::default()
        };
        assert!(excluded("meta/themes/signals.json", &custom));
        assert!(excluded("archive/old.md", &custom));
        assert!(!excluded("health/2026-09-21.md", &custom));
    }

    #[test]
    fn week_labels_and_recent_window() {
        let date = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        assert_eq!(week_label(date), "2026-W40");
        let weeks = recent_weeks(date, SERIES_WEEKS);
        assert_eq!(weeks.len(), SERIES_WEEKS);
        assert_eq!(weeks.last().unwrap(), "2026-W40");
        assert_eq!(weeks.first().unwrap(), "2026-W29");
        assert_eq!(recent_weeks(date, 4).len(), 4);
        assert_eq!(
            month_range(NaiveDate::from_ymd_opt(2025, 11, 15).unwrap(), date),
            [
                "2025-11", "2025-12", "2026-01", "2026-02", "2026-03", "2026-04", "2026-05",
                "2026-06", "2026-07", "2026-08", "2026-09"
            ]
        );
    }

    #[test]
    fn older_signals_files_decode_as_stale() {
        let old = r#"{"generated_at":"2026-09-30 21:21","commit":"abc","commits":3,"weeks":[],"themes":[],"threads":[],"open_loops":[{"folder":"x","now":2,"week_ago":1}],"rising":[],"fresh":[],"fading":[],"run_ms":1}"#;
        let signals: Signals = serde_json::from_str(old).unwrap();
        assert_eq!(signals.schema, 0);
        assert!(signals.open_loops.is_empty());
        assert!(signals.months.is_empty());
        assert!(signals.schema < SCHEMA);
    }

    #[test]
    fn loop_lines_are_not_terms_and_summaries_count_owners() {
        assert!(has_loop_marker("- ⏳ Grace owes a band read"));
        assert!(has_loop_marker("⚠️ verify the invite"));
        assert!(has_loop_marker("- ⚠️ verify the invite"));
        assert!(!has_loop_marker(
            "Status: onsite done; ⚠️ reminder lists only two rounds, but the plan holds."
        ));
        assert!(!has_loop_marker("- Grace owes a band read"));
        let today = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        let loops = vec![
            OpenLoop {
                marker: "⏰".into(),
                first_seen: "2026-09-08".into(),
                ..OpenLoop::default()
            },
            OpenLoop {
                marker: "⏳".into(),
                first_seen: "2026-09-29".into(),
                ..OpenLoop::default()
            },
            OpenLoop {
                marker: "⏳".into(),
                first_seen: "2026-10-01".into(),
                ..OpenLoop::default()
            },
        ];
        assert!(loops[0].owed_by_owner());
        assert_eq!(loops[0].age_days(today), 23);
        assert_eq!(
            open_loops_summary(&loops, "Ada", today),
            "1 owed by Ada, 2 waiting, oldest 23 days"
        );
        assert_eq!(open_loops_summary(&[], "Ada", today), "no open loops");
    }

    #[test]
    fn open_loops_come_from_git_with_blame_dates() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        // Test setup only: a blocking git call is fine here.
        #[allow(clippy::disallowed_methods)]
        let run = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_AUTHOR_DATE", "2026-09-08T12:00:00")
                .env("GIT_COMMITTER_DATE", "2026-09-08T12:00:00")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "Test"]);
        std::fs::create_dir_all(repo.join("companies/acme")).unwrap();
        std::fs::create_dir_all(repo.join("people")).unwrap();
        std::fs::write(repo.join("people/grace-hopper.md"), "# Grace Hopper\n").unwrap();
        std::fs::write(
            repo.join("companies/acme/CLAUDE.md"),
            "# Acme\n## ⏰ To-do\n- ⏳ Grace Hopper owes the band read\n- ⏰ Send the deck to Acme\n- plain line\n",
        )
        .unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "seed"]);
        let config = BrainConfig::default();
        let tree: Vec<String> = git(repo, &["ls-tree", "-r", "--name-only", "HEAD"])
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let vocabulary = Vocabulary::from_tree(&tree, &[], &config);
        let today = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        let loops =
            collect_open_loops(repo, &tree.into_iter().collect(), &vocabulary, today).unwrap();
        assert_eq!(loops.len(), 2, "{loops:?}");
        assert_eq!(loops[0].marker, "⏳");
        assert_eq!(loops[0].line, 3);
        assert_eq!(loops[0].text, "Grace Hopper owes the band read");
        assert_eq!(loops[0].counterparty.as_deref(), Some("Grace Hopper"));
        assert_eq!(loops[0].first_seen, "2026-09-08");
        assert_eq!(loops[0].age_days(today), 23);
        assert_eq!(loops[1].marker, "⏰");
        assert_eq!(loops[1].folder, "companies");
        assert_eq!(loops[1].counterparty, None);
    }

    #[test]
    fn shared_themes_follow_current_git_exclusions_and_require_subject_evidence() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let repo = directory.path();
        let config = BrainConfig::default();
        let write = |path: &str, text: &str| -> Result<()> {
            let path = repo.join(path);
            std::fs::create_dir_all(path.parent().context("test note has no parent")?)?;
            Ok(std::fs::write(path, text)?)
        };
        git(repo, &["init", "-q", "-b", "main"])?;
        git(repo, &["config", "user.name", "Test"])?;
        git(repo, &["config", "user.email", "test@example.org"])?;
        git(repo, &["config", "commit.gpgsign", "false"])?;
        let shared = "notes/Équipe: \"shared\".md";
        let subjects = "## Water reuse\n**Customer Retention** with [[Jordan Ellis]].\n**Jordan Ellis** met **Avery**.\nProject Marigold and Ocean Chemistry.\n";
        let private = "++ b/notes/public.md\n**Confidential Pricing** and **Customer Retention**.\n- ⏰ Private follow-up\n";
        write("projects/project-marigold/plan.md", "")?;
        write("notes/topics.md", "---\ntopics: [Ocean Chemistry]\n---\n")?;
        write(
            "themes/pins.md",
            "- pin: Confidential Pricing\n- pin: Obsolete Budget\n",
        )?;
        write("personal/private.md", private)?;
        write(
            "removed/draft.md",
            "**Obsolete Budget**\n- ⏳ Removed follow-up\n",
        )?;
        write("local/draft.md", "- ⏳ Local follow-up\n")?;
        write("people/private-person.md", "# Private Person\n")?;
        write("notes/draft.md", "- ⏳ Hidden draft\n")?;
        write(
            shared,
            &format!("{}- ⏳ Shared follow-up\n", subjects.repeat(3)),
        )?;
        git(repo, &["add", "-A"])?;
        git(
            repo,
            &["commit", "-qm", "First week", "--date=2025-01-06T12:00:00Z"],
        )?;
        write("notes/public.md", &subjects.repeat(3))?;
        git(repo, &["add", "-A"])?;
        git(
            repo,
            &[
                "commit",
                "-qm",
                "Second week",
                "--date=2025-01-20T12:00:00Z",
            ],
        )?;

        let before = run_pass(repo)?;
        assert!(
            before
                .themes
                .iter()
                .any(|theme| theme.id == "confidential pricing")
        );
        assert!(load_signals(repo, &config).is_ok());
        write(
            ".gitignore",
            "personal/\nremoved/\npeople/private-person.md\n",
        )?;
        write(
            "notes/.gitignore",
            "*.md\n!public.md\n!Équipe*\n!topics.md\n",
        )?;
        write(".git/info/exclude", "local/\n")?;
        git(repo, &["rm", "-q", "--cached", "--", "removed/draft.md"])?;
        write(
            "personal/never-tracked.md",
            "### Untracked Budget\n- ⏰ Untracked follow-up\n",
        )?;
        assert!(
            load_signals(repo, &config).is_err(),
            "do not display or send an older snapshot"
        );
        let signals = run_pass(repo)?;
        let persisted = std::fs::read_to_string(config.themes_path(repo, SIGNALS_NAME))?;
        let markdown = std::fs::read_to_string(config.themes_path(repo, THEMES_NAME))?;
        let vocabulary = dictation_vocabulary(repo)?;
        for private in [
            "Confidential Pricing",
            "Obsolete Budget",
            "Private Person",
            "Private follow-up",
            "Removed follow-up",
            "Local follow-up",
            "Hidden draft",
            "Untracked",
        ] {
            assert!(!persisted.contains(private), "{private} in shared JSON");
            assert!(!markdown.contains(private), "{private} in shared Markdown");
            assert!(!vocabulary.iter().any(|word| word == private));
        }
        for (subject, mentions) in [
            ("water reuse", 6),
            ("customer retention", 6),
            ("project marigold", 6),
            ("ocean chemistry", 7), // includes the explicit topic declaration
        ] {
            let theme = signals
                .themes
                .iter()
                .find(|theme| theme.id == subject)
                .expect(subject);
            assert_eq!(theme.total, mentions, "{subject}");
        }
        assert!(
            signals
                .themes
                .iter()
                .all(|theme| !["jordan ellis", "avery"].contains(&theme.id.as_str()))
        );
        assert_eq!(signals.open_loops.len(), 1);
        assert_eq!(signals.open_loops[0].file, shared);
        assert_eq!(signals.open_loop_counts.len(), 1);
        assert_eq!(signals.open_loop_counts[0].now, 1);
        assert_eq!(signals.open_loop_counts[0].folder, "notes");
        assert_eq!(
            load_signals(repo, &config)?.source_fingerprint,
            signals.source_fingerprint
        );
        Ok(())
    }

    #[test]
    fn noise_sources_and_momentum_cap() {
        let noise = BrainConfig::default().themes.noise_dirs;
        assert!(is_noise_source(
            &["companies/acme/itinerary.md".into()],
            &noise
        ));
        assert!(is_noise_source(
            &[
                "companies/acme/itinerary/day1.md".into(),
                "companies/acme/roster.md".into()
            ],
            &noise
        ));
        assert!(!is_noise_source(
            &[
                "companies/acme/itinerary.md".into(),
                "companies/acme/CLAUDE.md".into()
            ],
            &noise
        ));
        assert!(is_noise_source(
            &["companies/acme/CLAUDE.md".into()],
            &noise
        ));
        let theme = Theme {
            momentum: Some(124.5),
            prior: 5,
            ..Theme::default()
        };
        assert_eq!(momentum_label(&theme), "x20+");
        let theme = Theme {
            momentum: Some(3.25),
            ..Theme::default()
        };
        assert_eq!(momentum_label(&theme), "x3.2");
    }
}

#[cfg(test)]
mod real_brain {
    use super::*;

    /// Runs the pass on a real brain checkout (`BRAINZ_WORKSPACE`, default
    /// `~/brain`) and writes its themes folder there.
    /// `cargo test -p brainz_calendar real_brain -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn run_on_brain() {
        let repo = std::env::var("BRAINZ_WORKSPACE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap()).join("brain"));
        let signals = run_pass(&repo).unwrap();
        println!(
            "commit {} commits {} run {}ms themes {}",
            signals.commit,
            signals.commits,
            signals.run_ms,
            signals.themes.len()
        );
        for theme in signals.themes.iter().take(40) {
            println!(
                "{:<32} total {:>4} weeks {:>2} {} {:>6} folders {:?}",
                theme.name,
                theme.total,
                theme.weeks_active,
                sparkline(&theme.series),
                momentum_label(theme),
                theme
                    .folders
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
            );
        }
        println!("RISING {:?}", signals.rising);
        println!("FADING {:?}", signals.fading);
        for t in &signals.threads {
            println!(
                "THREAD {} {:?} gaps {}",
                t.theme,
                t.folders,
                t.links.iter().filter(|l| !l.linked).count()
            );
        }
        println!(
            "LOOPS {:?}",
            signals
                .open_loop_counts
                .iter()
                .map(|l| (l.folder.as_str(), l.now, l.week_ago))
                .collect::<Vec<_>>()
        );
        println!("OPEN LOOPS {}", signals.open_loops.len());
        for l in signals.open_loops.iter().take(10) {
            println!(
                "  {} {:>3}d {:<24} {}:{} {}",
                l.marker,
                l.age_days(Local::now().date_naive()),
                l.counterparty.as_deref().unwrap_or("-"),
                l.file,
                l.line,
                l.text.chars().take(60).collect::<String>()
            );
        }
        for want in ["pls", "product-led sales"] {
            if let Some(t) = signals.themes.iter().find(|t| t.id == want) {
                println!("CHECK {want}: {:?}", t.series);
            } else {
                println!("CHECK {want}: not a theme");
            }
        }
    }

    #[test]
    fn loop_line_wants_the_marker_first_and_no_closing_glyph() {
        assert_eq!(
            loop_line("- ⏳ Lea to come back with the counter"),
            Some(("⏳", "Lea to come back with the counter".to_owned()))
        );
        assert_eq!(
            loop_line("> **Next:** ⏰ send Hilmar the Armature link"),
            Some(("⏰", "send Hilmar the Armature link".to_owned()))
        );
        assert_eq!(
            loop_line("3. ⏳ Rich to confirm the comp band"),
            Some(("⏳", "Rich to confirm the comp band".to_owned()))
        );
        assert_eq!(
            loop_line("3. Open loops tab. Lines with ⏳, ✅, or ⚠️ are excluded."),
            None
        );
        assert_eq!(
            loop_line("🟢🟢 ADIL CALL DONE 9/18. ⏳ notes to sync"),
            None
        );
        assert_eq!(loop_line("- ✅ sent (2026-09-25) .. was ⏳"), None);
        assert_eq!(loop_line("| ⏳ | waiting |"), None);
        assert_eq!(loop_line("## ⏳ Waiting"), None);
        assert_eq!(loop_line("- ⏳"), None);
        assert_eq!(loop_line("Sent thank-yous; ⏳ Toni to reply"), None);
    }
}

pub(crate) fn list_values(note: &str, key: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut inside = false;
    let mut in_front = false;
    for (ix, line) in note.lines().enumerate() {
        if ix == 0 {
            in_front = line.trim() == "---";
            continue;
        }
        if !in_front {
            break;
        }
        if line.trim() == "---" {
            break;
        }
        if inside {
            if let Some(item) = line.trim().strip_prefix("- ") {
                values.push(item.trim().trim_matches('"').to_owned());
                continue;
            }
            if line.starts_with(' ') {
                continue;
            }
            inside = false;
        }
        if let Some(rest) = line.strip_prefix(key)
            && let Some(rest) = rest.strip_prefix(':')
        {
            let rest = rest.trim();
            if let Some(inline) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                values.extend(
                    inline
                        .split(',')
                        .map(|item| item.trim().trim_matches('"').to_owned())
                        .filter(|item| !item.is_empty()),
                );
            } else if rest.is_empty() {
                inside = true;
            }
        }
    }
    values
}
