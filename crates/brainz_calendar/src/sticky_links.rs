//! Brainz: link chips on stickies. A pasted link folds into a small chip with
//! the site's logo and the name of what it points to: the pull request's
//! title, the Google Doc's name, the Figma file, the Linear issue. A label is
//! read from the URL straight away, then a better title is fetched in the
//! background and remembered in `link-titles.json`, so chips stay named on
//! the next launch and without a network.

use std::{
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Site {
    GitHub,
    Slack,
    GoogleDoc,
    GoogleSheet,
    GoogleSlides,
    Linear,
    Figma,
    Notion,
    Web,
}

impl Site {
    /// A logo bundled with Brainz, when there is one.
    pub(crate) fn logo(self) -> Option<&'static str> {
        match self {
            Site::Slack => Some("icons/brainz/logos/slack.png"),
            Site::Linear => Some("icons/brainz/logos/linear.png"),
            Site::Figma => Some("icons/brainz/logos/figma.png"),
            Site::Notion => Some("icons/brainz/logos/notion.png"),
            _ => None,
        }
    }

    pub(crate) fn icon(self) -> ui::IconName {
        match self {
            Site::GitHub => ui::IconName::Github,
            Site::GoogleDoc | Site::GoogleSheet | Site::GoogleSlides => ui::IconName::File,
            _ => ui::IconName::Link,
        }
    }
}

/// Where each link sits in the text, with the link itself.
pub(crate) fn find_links(text: &str) -> Vec<(Range<usize>, String)> {
    let mut links = Vec::new();
    let mut search = 0;
    while let Some(found) = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| text[search..].find(scheme).map(|at| search + at))
        .min()
    {
        let rest = &text[found..];
        let mut end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
            .unwrap_or(rest.len());
        // Sentence punctuation after a link isn't part of it.
        while end > 0
            && matches!(
                rest.as_bytes()[end - 1],
                b'.' | b',' | b';' | b':' | b'!' | b'?' | b')' | b']'
            )
        {
            end -= 1;
        }
        let link = &rest[..end];
        if Url::parse(link).is_ok_and(|url| url.host_str().is_some()) {
            links.push((found..found + end, link.to_owned()));
        }
        search = found + end.max(1);
    }
    links
}

/// The site a link belongs to, and the best label the URL alone gives.
pub(crate) fn describe(link: &str) -> (Site, String) {
    let Ok(url) = Url::parse(link) else {
        return (Site::Web, link.to_owned());
    };
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_owned();
    let segments: Vec<String> = url
        .path_segments()
        .map(|segments| {
            segments
                .filter(|segment| !segment.is_empty())
                .map(|segment| urlencoding_decode(segment))
                .collect()
        })
        .unwrap_or_default();
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();

    if host == "github.com" {
        return (
            Site::GitHub,
            github_label(&segments).unwrap_or_else(|| "GitHub".into()),
        );
    }
    if host.ends_with("slack.com") {
        let label = match segments.as_slice() {
            ["archives", _, message, ..] if message.starts_with('p') => {
                if url.query_pairs().any(|(key, _)| key == "thread_ts") {
                    "Slack thread"
                } else {
                    "Slack message"
                }
            }
            ["archives", ..] | ["messages", ..] => "Slack channel",
            _ => "Slack",
        };
        return (Site::Slack, label.into());
    }
    if host == "docs.google.com" {
        return match segments.first().copied() {
            Some("spreadsheets") => (Site::GoogleSheet, "Google Sheet".into()),
            Some("presentation") => (Site::GoogleSlides, "Google Slides".into()),
            _ => (Site::GoogleDoc, "Google Doc".into()),
        };
    }
    if host == "linear.app" {
        // linear.app/<team>/issue/ABC-123/some-title
        if let Some(at) = segments.iter().position(|segment| *segment == "issue") {
            let key = segments.get(at + 1).map(|key| key.to_uppercase());
            let words = segments.get(at + 2).map(|slug| sentence(slug));
            let label = match (key, words) {
                (Some(key), Some(words)) => format!("{key} {words}"),
                (Some(key), None) => key,
                _ => "Linear".into(),
            };
            return (Site::Linear, label);
        }
        return (Site::Linear, "Linear".into());
    }
    if host == "figma.com" {
        // figma.com/design/<key>/<File-Name>
        let label = segments
            .get(2)
            .map(|name| name.replace('-', " "))
            .unwrap_or_else(|| "Figma".into());
        return (Site::Figma, label);
    }
    if host.ends_with("notion.so") || host.ends_with("notion.site") {
        // notion.so/<workspace>/Page-Title-<32 hex id>
        let label = segments
            .last()
            .map(|page| {
                let words: Vec<&str> = page.split('-').collect();
                let words = match words.split_last() {
                    Some((last, rest)) if last.len() >= 32 && !rest.is_empty() => rest.join(" "),
                    _ => String::new(),
                };
                words
            })
            .filter(|words| !words.is_empty())
            .unwrap_or_else(|| "Notion page".into());
        return (Site::Notion, label);
    }
    (Site::Web, host)
}

fn urlencoding_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len() + 0
            && let Ok(byte) = u8::from_str_radix(&segment[i + 1..(i + 3).min(segment.len())], 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// "some-issue-title" → "Some issue title".
fn sentence(slug: &str) -> String {
    let words = slug.replace('-', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

/// `owner/repo`, `owner/repo #33` or `owner/repo · path`.
fn github_label(segments: &[&str]) -> Option<String> {
    let (owner, repo) = match segments {
        [owner, repo, ..] => (*owner, repo.trim_end_matches(".git")),
        [owner] => return Some((*owner).to_owned()),
        _ => return None,
    };
    let base = format!("{owner}/{repo}");
    Some(match &segments[2..] {
        ["pull" | "issues" | "discussions", number, ..] => format!("{repo} #{number}"),
        ["commit", sha, ..] => format!("{repo}@{}", sha.chars().take(7).collect::<String>()),
        ["blob" | "tree", _branch, rest @ ..] if !rest.is_empty() => {
            format!("{repo} · {}", rest.last().unwrap_or(&""))
        }
        _ => base,
    })
}

/// Fetched titles, by link. `None` = tried and nothing better was found.
static TITLES: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(|| {
    let saved = std::fs::read(titles_file())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    Mutex::new(saved)
});

fn titles_file() -> PathBuf {
    paths::data_dir().join("link-titles.json")
}

/// The label a chip shows: a fetched title when there is one.
pub(crate) fn label(link: &str) -> (Site, String) {
    let (site, fallback) = describe(link);
    let fetched = TITLES
        .lock()
        .ok()
        .and_then(|titles| titles.get(link).cloned().flatten());
    (site, fetched.unwrap_or(fallback))
}

/// Whether a title has been looked for yet.
pub(crate) fn needs_title(link: &str) -> bool {
    TITLES.lock().is_ok_and(|titles| !titles.contains_key(link))
}

/// Looks up a better title. Blocking on purpose: only ever called from the
/// background executor.
#[allow(clippy::disallowed_methods)]
pub(crate) fn fetch_title(link: &str) -> Option<String> {
    let (site, _) = describe(link);
    let title = match site {
        Site::GitHub => {
            github_title(link).or_else(|| page_title(link).and_then(|t| clean_github(&t)))
        }
        // Slack pages need a signed-in browser; the URL's label is all there is.
        Site::Slack => None,
        _ => page_title(link).map(|title| clean_title(site, &title)),
    }
    .filter(|title| !title.trim().is_empty() && !is_generic(site, title));
    if let Ok(mut titles) = TITLES.lock() {
        titles.insert(link.to_owned(), title.clone());
        if let Ok(json) = serde_json::to_vec_pretty(&*titles) {
            std::fs::write(titles_file(), json).ok();
        }
    }
    title
}

/// A pull request's or issue's title through the GitHub CLI, which also
/// reaches private repositories when `gh` is signed in.
#[allow(clippy::disallowed_methods)]
fn github_title(link: &str) -> Option<String> {
    let url = Url::parse(link).ok()?;
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let (owner, repo, kind, number) = match segments.as_slice() {
        [owner, repo, kind @ ("pull" | "issues"), number, ..] => (*owner, *repo, *kind, *number),
        _ => return None,
    };
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let endpoint = match kind {
        "pull" => format!("repos/{owner}/{repo}/pulls/{number}"),
        _ => format!("repos/{owner}/{repo}/issues/{number}"),
    };
    let gh = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())?;
    let output = std::process::Command::new(gh)
        .args(["api", &endpoint, "--jq", ".title"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let title = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!title.is_empty()).then(|| format!("#{number} {title}"))
}

/// The page's `<title>`, or its `og:title`, read with curl.
#[allow(clippy::disallowed_methods)]
fn page_title(link: &str) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/curl")
        .args([
            "--silent",
            "--location",
            "--max-time",
            "8",
            "--max-filesize",
            "3000000",
            "--user-agent",
            "Mozilla/5.0 (Macintosh) Brainz",
            "--",
            link,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    title_from_html(&String::from_utf8_lossy(&output.stdout))
}

pub(crate) fn title_from_html(html: &str) -> Option<String> {
    let og = html.find("property=\"og:title\"").and_then(|at| {
        let tag_start = html[..at].rfind('<')?;
        let tag_end = at + html[at..].find('>')?;
        let tag = &html[tag_start..tag_end];
        let content = tag.find("content=\"")? + "content=\"".len();
        let end = content + tag[content..].find('"')?;
        Some(tag[content..end].to_owned())
    });
    let title = og.or_else(|| {
        let lower = html.to_lowercase();
        let open = lower.find("<title")?;
        let start = open + lower[open..].find('>')? + 1;
        let end = start + lower[start..].find("</title>")?;
        Some(html[start..end].to_owned())
    })?;
    let title = unescape(title.trim())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!title.is_empty()).then_some(title)
}

fn unescape(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn clean_title(site: Site, title: &str) -> String {
    let suffixes: &[&str] = match site {
        Site::GoogleDoc => &[" - Google Docs"],
        Site::GoogleSheet => &[" - Google Sheets"],
        Site::GoogleSlides => &[" - Google Slides"],
        Site::Figma => &[" – Figma", " - Figma"],
        Site::Linear => &[" - Linear", " | Linear"],
        Site::Notion => &[" | Notion"],
        _ => &[],
    };
    let mut title = title.trim();
    for suffix in suffixes {
        title = title.trim_end_matches(suffix);
    }
    title.trim().to_owned()
}

/// GitHub's "<title> by <user> · Pull Request #33 · owner/repo".
fn clean_github(title: &str) -> Option<String> {
    let title = title.trim().trim_end_matches(" · GitHub");
    for marker in [" · Pull Request #", " · Issue #", " · Discussion #"] {
        if let Some((head, tail)) = title.split_once(marker) {
            let number: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            let head = head.rsplit_once(" by ").map(|(h, _)| h).unwrap_or(head);
            return Some(format!("#{number} {}", head.trim()));
        }
    }
    None
}

/// Titles that only name the service, or a sign-in page.
fn is_generic(site: Site, title: &str) -> bool {
    let lower = title.trim().to_lowercase();
    lower.contains("sign in")
        || lower.contains("log in")
        || lower.starts_with("login")
        || match site {
            Site::GoogleDoc | Site::GoogleSheet | Site::GoogleSlides => {
                lower.starts_with("google ")
            }
            Site::Linear => lower == "linear",
            Site::Figma => lower == "figma",
            Site::Notion => lower == "notion",
            Site::GitHub => lower == "github",
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_without_trailing_punctuation() {
        let text = "see https://github.com/a/b/pull/3, and (https://x.com/y).";
        let links = find_links(text);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].1, "https://github.com/a/b/pull/3");
        assert_eq!(&text[links[0].0.clone()], "https://github.com/a/b/pull/3");
        assert_eq!(links[1].1, "https://x.com/y");
    }

    #[test]
    fn labels_come_from_the_url() {
        assert_eq!(
            describe("https://github.com/acme/site/pull/42"),
            (Site::GitHub, "site #42".into())
        );
        assert_eq!(
            describe("https://acme.slack.com/archives/C01/p1700000000"),
            (Site::Slack, "Slack message".into())
        );
        assert_eq!(
            describe("https://docs.google.com/spreadsheets/d/abc/edit").0,
            Site::GoogleSheet
        );
        assert_eq!(
            describe("https://linear.app/acme/issue/ENG-12/fix-the-login-bug"),
            (Site::Linear, "ENG-12 Fix the login bug".into())
        );
        assert_eq!(
            describe("https://www.figma.com/design/k3y/Home-Page-v2?node-id=1"),
            (Site::Figma, "Home Page v2".into())
        );
        assert_eq!(
            describe("https://www.notion.so/acme/Launch-plan-0123456789abcdef0123456789abcdef"),
            (Site::Notion, "Launch plan".into())
        );
        assert_eq!(
            describe("https://example.com/a"),
            (Site::Web, "example.com".into())
        );
    }

    #[test]
    fn titles_are_read_and_cleaned() {
        let html = "<html><head><title>Q3 plan - Google Docs</title></head></html>";
        let title = title_from_html(html).unwrap();
        assert_eq!(clean_title(Site::GoogleDoc, &title), "Q3 plan");
        let og = r#"<meta property="og:title" content="Tom &amp; Jerry">"#;
        assert_eq!(title_from_html(og).as_deref(), Some("Tom & Jerry"));
        assert_eq!(
            clean_github("Fix it by octo · Pull Request #7 · a/b").as_deref(),
            Some("#7 Fix it")
        );
        assert!(is_generic(Site::GoogleDoc, "Google Docs: Sign-in"));
    }
}
