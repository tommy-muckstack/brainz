//! Brainz: stickies. Small notes that float over every app, like the avatar.
//! They are kept in `stickies.json` under the data directory, with their text,
//! where they sit, and whether they are shown. They only appear while the
//! avatar is on screen, and they take the avatar's color, so changing the
//! avatar's color recolors them too.

use std::{ops::Range, path::PathBuf};

use gpui::{App, Global};
use serde::{Deserialize, Serialize};
use util::ResultExt as _;

/// Width and height a new sticky opens at, in points.
const DEFAULT_SIZE: (f32, f32) = (210., 176.);
/// How far each duplicate is nudged from the note it copies.
const DUPLICATE_OFFSET: f32 = 28.;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Sticky {
    pub id: u64,
    pub text: String,
    /// Whether its window should be on screen while the avatar is.
    pub shown: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// When its text last changed, in Unix seconds. Older notes lack it.
    #[serde(default)]
    pub edited: Option<i64>,
    /// Put away: no window, and listed only under Archived in the menu.
    #[serde(default)]
    pub archived: bool,
    /// Its own paper color, by palette name; none follows the avatar's.
    #[serde(default)]
    pub color: Option<String>,
}

fn now_seconds() -> i64 {
    chrono::Local::now().timestamp()
}

/// A short name for a note, made from its text: the first line without its
/// bullet or box, a link as its site, cut at a word near 30 characters.
pub fn title(text: &str) -> String {
    let Some(line) = text.lines().map(clean_line).find(|line| !line.is_empty()) else {
        return "Blank sticky".to_owned();
    };
    if let Some(site) = link_site(&line) {
        return site;
    }
    let line = line.trim_end_matches([':', '.', ',', ';', '-', ' ']);
    const ROOM: usize = 30;
    let short = if line.chars().count() <= ROOM {
        line.to_owned()
    } else {
        let cut: String = line.chars().take(ROOM).collect();
        let cut = match cut.rfind(' ') {
            Some(space) if space > ROOM / 2 => cut[..space].to_owned(),
            _ => cut,
        };
        format!("{}…", cut.trim_end_matches([':', '.', ',', ';', '-', ' ']))
    };
    let mut chars = short.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Blank sticky".to_owned(),
    }
}

/// The rest of a note after its title, as one run of plain text for a small
/// preview: markers dropped, lines joined with a dot.
pub fn preview(text: &str) -> String {
    text.lines()
        .map(clean_line)
        .skip_while(|line| line.is_empty())
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// How many of a note's boxes are ticked, out of how many, if it has any.
pub fn progress(text: &str) -> Option<(usize, usize)> {
    let boxes = checkboxes(text);
    (!boxes.is_empty()).then(|| {
        (
            boxes.iter().filter(|(_, checked)| *checked).count(),
            boxes.len(),
        )
    })
}

/// When a note was last changed, the way a person would say it.
pub fn edited_label(edited: i64, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::TimeZone as _;
    let Some(when) = chrono::Local.timestamp_opt(edited, 0).single() else {
        return String::new();
    };
    let minutes = (now - when).num_minutes();
    let days = (now.date_naive() - when.date_naive()).num_days();
    match (minutes, days) {
        (..1, _) => "Just now".to_owned(),
        (1..60, _) => format!("{minutes}m ago"),
        (_, 0) => format!("{}h ago", minutes / 60),
        (_, 1) => "Yesterday".to_owned(),
        (_, 2..7) => when.format("%A").to_string(),
        _ => when.format("%b %-d").to_string(),
    }
}

/// The note's paper and ink, which follow the avatar's color.
pub fn paper_and_ink() -> (gpui::Hsla, gpui::Hsla) {
    paper_and_ink_of(crate::quick_capture::avatar_swatch())
}

/// The paper and ink for a note whose paper is `swatch`.
pub fn paper_and_ink_of(swatch: u32) -> (gpui::Hsla, gpui::Hsla) {
    let paper: gpui::Hsla = gpui::rgb(swatch).into();
    let ink = if paper.l < 0.3 { 0xf3f0e8 } else { 0x2b2b2b };
    (paper, gpui::rgb(ink).into())
}

/// The colors a sticky can be, the same palette as the avatar's.
pub const COLORS: &[(&str, u32)] = ui::BRAINZ_TAB_COLORS;

/// A note's paper color: its own pick, or the avatar's when it has none.
pub fn swatch_of(sticky: &Sticky) -> u32 {
    sticky
        .color
        .as_deref()
        .and_then(|name| COLORS.iter().find(|(color, _)| *color == name))
        .map_or_else(crate::quick_capture::avatar_swatch, |(_, swatch)| *swatch)
}

/// The paper color of the sticky with `id`.
fn swatch_by_id(id: u64, cx: &App) -> u32 {
    cx.try_global::<Stickies>()
        .and_then(|state| state.saved.stickies.iter().find(|sticky| sticky.id == id))
        .map_or_else(crate::quick_capture::avatar_swatch, swatch_of)
}

/// A line without its leading bullet, box or heading marks.
fn clean_line(line: &str) -> String {
    let mut line = line.trim();
    loop {
        let stripped = [BULLET, BOX, CHECKED, "- ", "* ", "[ ] ", "[x] ", "[X] "]
            .iter()
            .find_map(|marker| line.strip_prefix(marker))
            .or_else(|| line.starts_with('#').then(|| line.trim_start_matches('#')));
        match stripped {
            Some(rest) => line = rest.trim_start(),
            None => return strip_marks(line),
        }
    }
}

/// A line that is just a link reads better as the site it points to.
fn link_site(line: &str) -> Option<String> {
    let rest = line
        .strip_prefix("https://")
        .or_else(|| line.strip_prefix("http://"))?;
    if rest.contains(char::is_whitespace) {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then(|| host.to_owned())
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
struct Saved {
    next_id: u64,
    stickies: Vec<Sticky>,
}

#[derive(Default)]
struct Stickies {
    saved: Saved,
}

impl Global for Stickies {}

fn file() -> PathBuf {
    paths::data_dir().join("stickies.json")
}

fn load() -> Saved {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|text| serde_json::from_str(&text).log_err())
        .unwrap_or_default()
}

fn save(saved: &Saved) {
    // Tests drive real sticky views; they must never touch the real file.
    if cfg!(test) {
        return;
    }
    match serde_json::to_string_pretty(saved) {
        Ok(text) => {
            std::fs::write(file(), text).log_err();
        }
        Err(error) => log::warn!("brainz: could not save stickies: {error}"),
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(Stickies { saved: load() });
}

/// Every sticky, in the order they were made.
pub fn list(cx: &App) -> Vec<Sticky> {
    cx.try_global::<Stickies>()
        .map(|state| state.saved.stickies.clone())
        .unwrap_or_default()
}

/// The stickies in or out of the archive, the most recently edited first.
/// Never-edited notes go last, newest of those first.
pub fn by_recent(archived: bool, cx: &App) -> Vec<Sticky> {
    let mut stickies: Vec<Sticky> = list(cx)
        .into_iter()
        .filter(|sticky| sticky.archived == archived)
        .collect();
    sort_by_recent(&mut stickies);
    stickies
}

fn sort_by_recent(stickies: &mut [Sticky]) {
    stickies.sort_by(|a, b| b.edited.cmp(&a.edited).then(b.id.cmp(&a.id)));
}

/// Changes the saved notes, writes them to disk, and returns the result.
fn mutate<R>(cx: &mut App, change: impl FnOnce(&mut Saved) -> R) -> R {
    let state = cx.default_global::<Stickies>();
    let result = change(&mut state.saved);
    save(&state.saved);
    result
}

/// Makes a new sticky near the top of the primary screen. The avatar's arm
/// pops it in, and the window opens once the puff lands.
pub fn add(cx: &mut App) {
    add_with_text(String::new(), cx)
}

pub(crate) fn add_with_text(text: String, cx: &mut App) {
    let (x, y) = cx
        .primary_display()
        .map(|display| {
            let bounds = display.bounds();
            (
                f32::from(bounds.origin.x) + f32::from(bounds.size.width) - DEFAULT_SIZE.0 - 120.,
                f32::from(bounds.origin.y) + 120.,
            )
        })
        .unwrap_or((400., 120.));
    mutate(cx, |saved| {
        let offset = saved.stickies.len() as f32 * DUPLICATE_OFFSET;
        saved.next_id += 1;
        saved.stickies.push(Sticky {
            id: saved.next_id,
            text,
            shown: true,
            x: x - offset,
            y: y + offset,
            width: DEFAULT_SIZE.0,
            height: DEFAULT_SIZE.1,
            edited: Some(now_seconds()),
            archived: false,
            color: None,
        });
    });
    crate::quick_capture::react(cx, crate::quick_capture::Reaction::PopIn);
    sync_after(cx, crate::quick_capture::ARM_REACH);
}

/// Runs `sync` once `delay` has passed, so windows open or close on the puff.
fn sync_after(cx: &mut App, delay: std::time::Duration) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        cx.update(sync);
    })
    .detach();
}

/// Copies a sticky's text into a new note just beside it.
pub fn duplicate(id: u64, cx: &mut App) {
    mutate(cx, |saved| {
        let Some(original) = saved
            .stickies
            .iter()
            .find(|sticky| sticky.id == id)
            .cloned()
        else {
            return;
        };
        saved.next_id += 1;
        saved.stickies.push(Sticky {
            id: saved.next_id,
            shown: true,
            x: original.x + DUPLICATE_OFFSET,
            y: original.y + DUPLICATE_OFFSET,
            edited: Some(now_seconds()),
            archived: false,
            ..original
        });
    });
    crate::quick_capture::react(cx, crate::quick_capture::Reaction::PopIn);
    sync_after(cx, crate::quick_capture::ARM_REACH);
}

/// Throws a sticky away, text and all.
pub fn delete(id: u64, cx: &mut App) {
    mutate(cx, |saved| saved.stickies.retain(|sticky| sticky.id != id));
    crate::quick_capture::react(cx, crate::quick_capture::Reaction::PopOut);
    sync_after(
        cx,
        crate::quick_capture::ARM_REACH + crate::quick_capture::ARM_PUFF,
    );
}

/// Shows or hides one sticky. A hidden sticky keeps its text and place.
pub fn set_shown(id: u64, shown: bool, cx: &mut App) {
    mutate(cx, |saved| {
        if let Some(sticky) = saved.stickies.iter_mut().find(|sticky| sticky.id == id) {
            sticky.shown = shown;
        }
    });
    cx.defer(sync);
}

/// Puts a sticky away, closing its window, or brings it back as it was.
pub fn set_archived(id: u64, archived: bool, cx: &mut App) {
    mutate(cx, |saved| {
        if let Some(sticky) = saved.stickies.iter_mut().find(|sticky| sticky.id == id) {
            sticky.archived = archived;
        }
    });
    if archived {
        crate::quick_capture::react(cx, crate::quick_capture::Reaction::PopOut);
        sync_after(
            cx,
            crate::quick_capture::ARM_REACH + crate::quick_capture::ARM_PUFF,
        );
    } else {
        cx.defer(sync);
    }
}

/// Gives a sticky its own paper color, or none to follow the avatar's.
pub fn set_color(id: u64, color: Option<&str>, cx: &mut App) {
    mutate(cx, |saved| {
        if let Some(sticky) = saved.stickies.iter_mut().find(|sticky| sticky.id == id) {
            sticky.color = color.map(str::to_owned);
        }
    });
    refresh(cx);
}

/// Shows a sticky if it is hidden or archived, then brings it to the front
/// with the cursor in its text.
pub fn open(id: u64, cx: &mut App) {
    mutate(cx, |saved| {
        if let Some(sticky) = saved.stickies.iter_mut().find(|sticky| sticky.id == id) {
            sticky.archived = false;
        }
    });
    set_shown(id, true, cx);
    // `set_shown` opens the window on a deferred sync, so focus after it.
    #[cfg(target_os = "macos")]
    cx.defer(move |cx| cx.defer(move |cx| windows::bring_forward(id, cx)));
}

fn set_text(id: u64, text: String, cx: &mut App) {
    mutate(cx, |saved| {
        if let Some(sticky) = saved.stickies.iter_mut().find(|sticky| sticky.id == id) {
            if sticky.text != text {
                sticky.text = text;
                sticky.edited = Some(now_seconds());
            }
        }
    });
}

fn set_place(id: u64, x: f32, y: f32, width: f32, height: f32, cx: &mut App) {
    mutate(cx, |saved| {
        if let Some(sticky) = saved.stickies.iter_mut().find(|sticky| sticky.id == id) {
            *sticky = Sticky {
                x,
                y,
                width,
                height,
                ..sticky.clone()
            };
        }
    });
}

/// Opens the windows for shown stickies while the avatar is up, and closes
/// the rest. Called whenever the avatar appears or goes, or a sticky changes.
pub fn sync(cx: &mut App) {
    #[cfg(target_os = "macos")]
    windows::sync(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// Redraws every sticky, e.g. after the avatar's color changes.
pub fn refresh(cx: &mut App) {
    #[cfg(target_os = "macos")]
    windows::refresh(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

const BULLET: &str = "• ";
pub(crate) const BOX: &str = "☐ ";
pub(crate) const CHECKED: &str = "☑ ";
/// Bold (⌘B), italic (⌘I), underline (⌘U) or strikethrough (⌘S). Kept in
/// the text as Markdown-friendly markers, `**words**`, `<i>words</i>`,
/// `<u>words</u>` and `~~words~~`, which are hidden on screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
}

impl Mark {
    const ALL: [Mark; 4] = [Mark::Bold, Mark::Italic, Mark::Underline, Mark::Strike];
}

impl Mark {
    fn open(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "<i>",
            Mark::Underline => "<u>",
            Mark::Strike => "~~",
        }
    }

    fn close(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "</i>",
            Mark::Underline => "</u>",
            Mark::Strike => "~~",
        }
    }
}

pub(crate) type Styled = crate::marked_text::Styled<Mark>;
use crate::marked_text::MarkEdit;

/// Every bold and underlined run in `text`. A run never spans lines, and
/// markers pair up left to right; an unpaired one stays plain text.
pub(crate) fn styled_runs(text: &str) -> Vec<Styled> {
    let mut runs = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        for mark in Mark::ALL {
            let mut from = 0;
            while let Some(open) = line[from..].find(mark.open()).map(|at| from + at) {
                let inner_start = open + mark.open().len();
                let Some(close) = line[inner_start..]
                    .find(mark.close())
                    .map(|at| inner_start + at)
                else {
                    break;
                };
                let close_end = close + mark.close().len();
                runs.push(Styled {
                    mark,
                    open: line_start + open..line_start + inner_start,
                    inner: line_start + inner_start..line_start + close,
                    close: line_start + close..line_start + close_end,
                });
                from = close_end;
            }
        }
        line_start += line.len() + 1;
    }
    runs.sort_by_key(|run| run.open.start);
    runs
}

/// `line` with its bold and underline markers taken out, for titles,
/// previews and finished items.
pub(crate) fn strip_marks(line: &str) -> String {
    let runs = styled_runs(line);
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    let mut cuts: Vec<Range<usize>> = runs
        .into_iter()
        .flat_map(|run| [run.open, run.close])
        .collect();
    cuts.sort_by_key(|cut| cut.start);
    for cut in cuts {
        if cut.start >= at {
            out.push_str(&line[at..cut.start]);
            at = cut.end;
        }
    }
    out.push_str(&line[at..]);
    out
}

/// What ⌘B or ⌘U does to `text` with `selection`: the edits, in order, as
/// `(range, replacement)`, and where the selection ends up afterwards.
///
/// - Inside a run of that style it is taken off, except that with the caret
///   at the very end of the run it steps out, so what you type next is plain.
/// - A selection gets wrapped, one run per line, leaving out list markers
///   and the spaces around the words.
/// - A bare caret wraps the word it is in, or, between words, starts an
///   empty run to type into.
pub(crate) fn toggle_mark(
    text: &str,
    selection: Range<usize>,
    mark: Mark,
) -> (Vec<(Range<usize>, String)>, Range<usize>) {
    let (open, close) = (mark.open(), mark.close());
    if let Some(run) = styled_runs(text).into_iter().find(|run| {
        run.mark == mark && run.inner.start <= selection.start && selection.end <= run.inner.end
    }) {
        if selection.is_empty() && selection.start == run.inner.end && !run.inner.is_empty() {
            return (Vec::new(), run.close.end..run.close.end);
        }
        let shift = |at: usize| at - open.len();
        return (
            vec![
                (run.open.clone(), String::new()),
                (run.close, String::new()),
            ],
            shift(selection.start)..shift(selection.end),
        );
    }
    if selection.is_empty() {
        let at = selection.start;
        let is_word = |c: char| c.is_alphanumeric() || c == '\'' || c == '_';
        let start = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(at, |(index, _)| index);
        let end = text[at..]
            .char_indices()
            .find(|(_, c)| !is_word(*c))
            .map_or(text.len(), |(index, _)| at + index);
        let caret = at + open.len();
        if start == end {
            return (vec![(at..at, format!("{open}{close}"))], caret..caret);
        }
        return (
            vec![
                (start..start, open.to_owned()),
                (end..end, close.to_owned()),
            ],
            caret..caret,
        );
    }
    let mut edits = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let line_end = line_start + line.len();
        let from = selection.start.max(line_start);
        let to = selection.end.min(line_end);
        if from < to {
            let mut part = &text[from..to];
            let mut start = from;
            if from == line_start
                && let Some((indent, marker)) = list_marker(part)
            {
                start += indent + marker;
                part = &part[indent + marker..];
            }
            let trimmed = part.trim_start();
            start += part.len() - trimmed.len();
            let end = start + trimmed.trim_end().len();
            if start < end {
                edits.push((start..start, open.to_owned()));
                edits.push((end..end, close.to_owned()));
            }
        }
        line_start = line_end + 1;
    }
    let added: usize = edits.iter().map(|(_, marker)| marker.len()).sum();
    let selection = match edits.as_slice() {
        [(first, _), (last, _)] => first.start + open.len()..last.start + open.len(),
        _ => selection.start..selection.end + added,
    };
    (edits, selection)
}

fn edit_styled_text(text: &str, selection: Range<usize>, key: MarkEdit) -> Option<(String, usize)> {
    crate::marked_text::edit(text, selection, key, &styled_runs(text), |previous| {
        let (indent, marker) = list_marker(previous)?;
        if previous.len() <= indent + marker {
            return None;
        }
        let mut prefix = previous[..indent].to_owned();
        prefix.push_str(&next_marker(&previous[indent..indent + marker]));
        Some(prefix)
    })
}

/// Lines that carry their marker onto the next line when Enter is pressed,
/// with the marker the new line starts with.
const CONTINUED_MARKERS: [(&str, &str); 3] = [(BULLET, BULLET), (BOX, BOX), (CHECKED, BOX)];

/// One step of list indentation, added by Tab and taken off by Shift-Tab.
const INDENT: &str = "    ";

/// The width of a line's leading spaces and tabs.
fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// The length of a numbered-list marker such as `12. ` at the start of `rest`.
fn number_marker(rest: &str) -> Option<usize> {
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && digits <= 3 && rest[digits..].starts_with(". ")).then_some(digits + 2)
}

/// A list line's indent and marker (bullet, box or number), as byte lengths.
fn list_marker(line: &str) -> Option<(usize, usize)> {
    let indent = indent_of(line);
    let rest = &line[indent..];
    [BULLET, BOX, CHECKED]
        .into_iter()
        .find(|marker| rest.starts_with(marker))
        .map(str::len)
        .or_else(|| number_marker(rest))
        .map(|marker| (indent, marker))
}

/// The marker the line after `marker` starts with when Enter is pressed:
/// the same bullet, an open box, or the next number.
fn next_marker(marker: &str) -> String {
    match CONTINUED_MARKERS.iter().find(|(from, _)| *from == marker) {
        Some((_, next)) => (*next).to_owned(),
        None => {
            let number: u32 = marker.trim_end_matches(". ").parse().unwrap_or(0);
            format!("{}. ", number + 1)
        }
    }
}

/// Tab or Shift-Tab on list lines: the edits that indent or outdent every
/// list line the selection touches, or `None` when it touches none, so Tab
/// keeps its usual meaning in plain text.
fn list_indent_edits(
    text: &str,
    selection: Range<usize>,
    outdent: bool,
) -> Option<Vec<(Range<usize>, String)>> {
    let mut edits = Vec::new();
    let mut any = false;
    let mut line_start = 0;
    for line in text.split('\n') {
        let line_end = line_start + line.len();
        if line_start <= selection.end && selection.start <= line_end {
            if let Some((indent, _)) = list_marker(line) {
                any = true;
                if !outdent {
                    edits.push((line_start..line_start, INDENT.to_owned()));
                } else if indent > 0 {
                    let cut = if line.starts_with('\t') {
                        1
                    } else {
                        indent.min(INDENT.len())
                    };
                    edits.push((line_start..line_start + cut, String::new()));
                }
            }
        }
        line_start = line_end + 1;
    }
    any.then_some(edits)
}

/// Where `offset` lands after `edits` (in order, not overlapping) are made.
fn shifted(offset: usize, edits: &[(Range<usize>, String)]) -> usize {
    let mut moved = offset as isize;
    for (range, replacement) in edits {
        if range.start < offset || (range.is_empty() && range.start == offset) {
            let removed = range.end.min(offset) - range.start;
            moved += replacement.len() as isize - removed as isize;
        }
    }
    moved.max(0) as usize
}

/// The byte offset where `new` gained one newline over `old`, if that is all
/// that changed. Typing the newline is the only way the text grows that way.
///
/// Next to another line break the new one could be either of them ("a\nb"
/// to "a\n\nb"), so `cursor`, where the caret ended up, says which: it sits
/// just after the break that was typed.
pub(crate) fn inserted_newline(old: &str, new: &str, cursor: Option<usize>) -> Option<usize> {
    if new.len() != old.len() + 1 {
        return None;
    }
    if let Some(typed) = cursor.and_then(|cursor| cursor.checked_sub(1))
        && new.as_bytes().get(typed) == Some(&b'\n')
        && new.as_bytes()[..typed] == old.as_bytes()[..typed]
        && new.as_bytes()[typed + 1..] == old.as_bytes()[typed..]
    {
        return Some(typed);
    }
    let prefix = old
        .as_bytes()
        .iter()
        .zip(new.as_bytes())
        .take_while(|(left, right)| left == right)
        .count();
    let rest_matches = old.as_bytes()[prefix..] == new.as_bytes()[prefix + 1..];
    (new.as_bytes().get(prefix) == Some(&b'\n') && rest_matches).then_some(prefix)
}

/// Edits that turn typed "- " or "* " into a round bullet, "[]" or "[ ]" into
/// an open checkbox and "[x]" into a checked one, and carry a bullet or
/// checkbox onto the next line when Enter is pressed after one. Enter on an
/// empty item ends the list instead. Each edit is `(start, end, replacement)`
/// in byte offsets of `new`.
#[cfg(test)]
fn bullet_edits(old: &str, new: &str) -> Vec<(usize, usize, &'static str)> {
    leaked(bullet_edits_at(old, new, None))
}

/// Edits with `&'static str` replacements, so tests can compare them to
/// literals.
#[cfg(test)]
fn leaked(edits: Vec<(usize, usize, String)>) -> Vec<(usize, usize, &'static str)> {
    edits
        .into_iter()
        .map(|(start, end, text)| (start, end, &*Box::leak(text.into_boxed_str())))
        .collect()
}

/// [`bullet_edits`], knowing where the caret is after the edit.
fn bullet_edits_at(old: &str, new: &str, cursor: Option<usize>) -> Vec<(usize, usize, String)> {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut line_start = 0;
    for line in new.split('\n') {
        let indent = indent_of(line);
        if line[indent..].starts_with("- ") || line[indent..].starts_with("* ") {
            edits.push((line_start + indent, line_start + indent + 1, "•".to_owned()));
        }
        for (token, replacement) in [
            ("[ ]", BOX),
            ("[]", BOX),
            ("[x]", CHECKED),
            ("[X]", CHECKED),
        ] {
            if let Some(index) = line.find(token) {
                // The space that follows a typed box is part of the box.
                let mut end = index + token.len();
                if line[end..].starts_with(' ') {
                    end += 1;
                }
                edits.push((line_start + index, line_start + end, replacement.to_owned()));
                break;
            }
        }
        line_start += line.len() + 1;
    }
    if old.split('\n').count() == new.split('\n').count() {
        let old_lines: Vec<&str> = old.split('\n').collect();
        let mut line_start = 0;
        for (index, line) in new.split('\n').enumerate() {
            let marker = old_lines.get(index).and_then(|old_line| {
                [BOX, CHECKED]
                    .into_iter()
                    .find(|marker| old_line.trim_start().starts_with(marker))
            });
            // A line that still starts with a box character, or is being
            // made into a list or box by the edits above, is left alone.
            // Backspace on an empty item deletes its space and would leave a
            // bare box or bullet glyph behind; clear the whole marker.
            let old_line = old_lines.get(index).copied().unwrap_or_default();
            // An indented one steps back out a level instead.
            let indent = indent_of(line);
            if indent_of(old_line) == indent
                && let Some(marker) = [BOX, CHECKED, BULLET].into_iter().find(|marker| {
                    &old_line[indent..] == *marker && &line[indent..] == marker.trim_end()
                })
            {
                let replacement = if indent == 0 {
                    String::new()
                } else {
                    let kept = &line[..indent - indent.min(INDENT.len())];
                    format!("{kept}{marker}")
                };
                edits.push((line_start, line_start + line.len(), replacement));
                line_start += line.len() + 1;
                continue;
            }
            let trimmed = &line[indent..];
            let keeps_box = trimmed.starts_with('☐') || trimmed.starts_with('☑');
            let is_being_converted =
                line.contains('[') || trimmed.starts_with("- ") || trimmed.starts_with("* ");
            if let Some(marker) = marker
                && !keeps_box
                && !is_being_converted
            {
                edits.push((line_start + indent, line_start + indent, marker.to_owned()));
            }
            line_start += line.len() + 1;
        }
    }
    if let Some(newline) = inserted_newline(old, new, cursor) {
        let previous_start = new[..newline].rfind('\n').map_or(0, |index| index + 1);
        let previous = &new[previous_start..newline];
        if let Some((indent, marker)) = list_marker(previous) {
            if previous.len() == indent + marker && indent > 0 {
                // Enter on an empty indented item steps it back out a level.
                let kept = &previous[..indent - indent.min(INDENT.len())];
                let marker = &previous[indent..];
                edits.push((previous_start, newline + 1, format!("{kept}{marker}")));
            } else if previous.len() == indent + marker {
                // Enter on an empty item ends the list.
                edits.push((previous_start, newline, String::new()));
            } else {
                let next = next_marker(&previous[indent..indent + marker]);
                let indent = &previous[..indent];
                edits.push((newline + 1, newline + 1, format!("{indent}{next}")));
            }
        }
    }
    edits
}

/// The byte offset of each checkbox that starts a line, and whether it is checked.
fn checkboxes(text: &str) -> Vec<(usize, bool)> {
    let mut boxes = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let indent = indent_of(line);
        if line[indent..].starts_with(BOX) {
            boxes.push((line_start + indent, false));
        } else if line[indent..].starts_with(CHECKED) {
            boxes.push((line_start + indent, true));
        }
        line_start += line.len() + 1;
    }
    boxes
}

/// The byte range of every checked line, so its text can be struck through.
fn checked_lines(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        if line.trim_start().starts_with(CHECKED) {
            lines.push(line_start..line_start + line.len());
        }
        line_start += line.len() + 1;
    }
    lines
}

/// Splits a note into its open text and the words of its ticked items. The
/// ticked items show in a Completed list under the note, not in its text,
/// and are kept at the end of the saved note.
pub(crate) fn split_completed(text: &str) -> (String, Vec<String>) {
    let mut open = Vec::new();
    let mut done = Vec::new();
    for line in text.split('\n') {
        match line.trim_start().strip_prefix(CHECKED) {
            Some(words) => done.push(words.trim_start().to_owned()),
            None => open.push(line),
        }
    }
    (open.join("\n"), done)
}

/// The saved note: the open text, then each ticked item.
pub(crate) fn join_completed(open: &str, done: &[String]) -> String {
    if done.is_empty() {
        return open.to_owned();
    }
    let done = done
        .iter()
        .map(|words| format!("{CHECKED}{words}"))
        .collect::<Vec<_>>()
        .join("\n");
    if open.is_empty() {
        done
    } else {
        format!("{open}\n{done}")
    }
}

/// The byte ranges that remove each ticked line from `text`, newline
/// included, with the line's words.
fn ticked_line_removals(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    checked_lines(text)
        .into_iter()
        .map(|line| {
            let words = text[line.clone()]
                .trim_start()
                .strip_prefix(CHECKED)
                .unwrap_or_default()
                .to_owned();
            let removal = if text[line.end..].starts_with('\n') {
                line.start..line.end + 1
            } else if line.start > 0 {
                line.start - 1..line.end
            } else {
                line
            };
            (removal, words)
        })
        .collect()
}

/// `text` with line `from` moved so it becomes line `to` (counted after it
/// is taken out).
fn move_line(text: &str, from: usize, to: usize) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if from >= lines.len() {
        return text.to_owned();
    }
    let line = lines.remove(from);
    lines.insert(to.min(lines.len()), line);
    lines.join("\n")
}

use crate::marked_text::minimal_edit;

#[cfg(test)]
mod tests {
    use super::{
        bullet_edits, bullet_edits_at, checkboxes, checked_lines, join_completed, leaked,
        minimal_edit, move_line, split_completed, ticked_line_removals,
    };

    #[test]
    fn most_recently_edited_comes_first() {
        let note = |id, edited| super::Sticky {
            id,
            text: String::new(),
            shown: true,
            x: 0.,
            y: 0.,
            width: 0.,
            height: 0.,
            edited,
            archived: false,
            color: None,
        };
        let mut stickies = vec![
            note(1, Some(100)),
            note(2, None),
            note(3, Some(300)),
            note(4, None),
            note(5, Some(200)),
        ];
        super::sort_by_recent(&mut stickies);
        let order: Vec<u64> = stickies.iter().map(|sticky| sticky.id).collect();
        assert_eq!(order, [3, 5, 1, 4, 2]);
    }

    #[test]
    fn dragging_a_row_moves_its_line() {
        let text = "List\n☐ a\n☐ b\n☐ c";
        assert_eq!(move_line(text, 3, 1), "List\n☐ c\n☐ a\n☐ b");
        assert_eq!(move_line(text, 1, 3), "List\n☐ b\n☐ c\n☐ a");
        assert_eq!(move_line(text, 2, 2), text);
        let moved = move_line(text, 1, 2);
        let (range, replacement) = minimal_edit(text, &moved);
        let mut applied = text.to_owned();
        applied.replace_range(range.clone(), &replacement);
        assert_eq!(applied, moved);
        assert!(range.start >= "List\n☐ ".len());
        assert_eq!(minimal_edit("same", "same"), (4..4, String::new()));
    }

    #[test]
    fn dash_and_star_become_bullets_only_at_the_start_of_a_line() {
        assert_eq!(
            bullet_edits("", "- a\n* b\nc - d"),
            vec![(0, 1, "•"), (4, 5, "•")]
        );
    }

    #[test]
    fn typed_boxes_become_checkboxes_and_absorb_their_space() {
        assert_eq!(bullet_edits("", "[] buy milk"), vec![(0, 3, "☐ ")]);
        assert_eq!(bullet_edits("", "[ ]x"), vec![(0, 3, "☐ ")]);
        assert_eq!(bullet_edits("", "[x] done"), vec![(0, 4, "☑ ")]);
    }

    #[test]
    fn enter_after_a_bullet_starts_the_next_bullet() {
        assert_eq!(bullet_edits("• a", "• a\n"), vec![(6, 6, "• ")]);
    }

    #[test]
    fn enter_after_a_checkbox_starts_an_open_checkbox() {
        assert_eq!(bullet_edits("☑ a", "☑ a\n"), vec![(6, 6, "☐ ")]);
    }

    #[test]
    fn edit_styled_text_handles_mixed_runs_lists_and_literal_stars() {
        use super::{MarkEdit::*, edit_styled_text};
        let edit = |text: &str, at, key| edit_styled_text(text, at..at, key).unwrap();
        for (open, close) in [
            ("**", "**"),
            ("<i>", "</i>"),
            ("<u>", "</u>"),
            ("~~", "~~"),
            ("**<i>", "</i>**"),
        ] {
            let text = format!("{open}ab{close}");
            let first = format!("{open}a{close}");
            assert_eq!(edit(&text, open.len(), Enter).0, format!("\n{text}"));
            assert_eq!(
                edit(&text, open.len() + 1, Enter).0,
                format!("{first}\n{open}b{close}")
            );
            assert_eq!(edit(&text, open.len() + 2, Enter).0, format!("{text}\n"));
            assert_eq!(edit(&text, text.len(), Backspace).0, first);
            assert_eq!(edit(&first, first.len(), Backspace), (String::new(), 0));
        }
        assert_eq!(
            edit("  ☐ **abcd**", "  ☐ **ab".len(), Enter).0,
            "  ☐ **ab**\n  ☐ **cd**"
        );
        assert_eq!(edit("9. **ab**", 7, Enter).0, "9. **ab**\n10. ");
        assert_eq!(edit("****", 2, Backspace), (String::new(), 0));
        assert_eq!(edit("****", 2, Enter), ("\n".into(), 1));
        assert_eq!(
            edit_styled_text("**abc** hi <u>def</u>", 4..15, Delete)
                .unwrap()
                .0,
            "**ab**<u>ef</u>"
        );
        assert!(edit_styled_text("**unpaired", 2..2, Delete).is_none());
    }

    #[test]
    fn bold_and_underline_runs_are_found_per_line() {
        use super::{Mark, styled_runs};
        let runs = styled_runs("a **b** <u>c</u>\n**open");
        assert_eq!(runs.len(), 2);
        assert_eq!((runs[0].mark, runs[0].inner.clone()), (Mark::Bold, 4..5));
        assert_eq!(
            (runs[1].mark, runs[1].inner.clone()),
            (Mark::Underline, 11..12)
        );
        assert_eq!(super::title("**Big** <u>day</u>"), "Big day");
    }

    #[test]
    fn command_b_wraps_unwraps_and_steps_out() {
        use super::{Mark, toggle_mark};
        let apply = |text: &str, selection: std::ops::Range<usize>, mark| {
            let (edits, selection) = toggle_mark(text, selection, mark);
            let mut text = text.to_owned();
            for (range, replacement) in edits.into_iter().rev() {
                text.replace_range(range, &replacement);
            }
            (text, selection)
        };
        // A selection is wrapped and stays selected.
        assert_eq!(
            apply("say hi now", 4..6, Mark::Bold),
            ("say **hi** now".into(), 6..8)
        );
        // Again on the same words takes it off.
        assert_eq!(
            apply("say **hi** now", 6..8, Mark::Bold),
            ("say hi now".into(), 4..6)
        );
        // A caret in a word wraps the word.
        assert_eq!(
            apply("say hi", 5..5, Mark::Underline),
            ("say <u>hi</u>".into(), 8..8)
        );
        // A caret between words starts an empty run to type into.
        assert_eq!(apply("say ", 4..4, Mark::Bold), ("say ****".into(), 6..6));
        // At the end of a run it steps out instead.
        assert_eq!(
            apply("**hi** x", 4..4, Mark::Bold),
            ("**hi** x".into(), 6..6)
        );
        // Lines are wrapped one by one, without their boxes or bullets.
        assert_eq!(
            apply("☐ milk\n• eggs", 0..17, Mark::Bold).0,
            "☐ **milk**\n• **eggs**"
        );
    }

    #[test]
    fn enter_above_more_lines_uses_the_caret_to_find_the_new_break() {
        // Typed at the end of "☐ a": the new line gets a box.
        assert_eq!(
            leaked(bullet_edits_at("☐ a\nb", "☐ a\n\nb", Some(6))),
            vec![(6, 6, "☐ ")]
        );
        // Typed at the start of "b": the box line is untouched.
        assert_eq!(
            leaked(bullet_edits_at("☐ a\nb", "☐ a\n\nb", Some(7))),
            vec![]
        );
    }

    #[test]
    fn enter_on_an_empty_bullet_ends_the_list() {
        assert_eq!(bullet_edits("• a\n• ", "• a\n• \n"), vec![(6, 10, "")]);
    }

    #[test]
    fn backspace_on_an_empty_item_clears_its_marker() {
        assert_eq!(bullet_edits("a\n☐ ", "a\n☐"), vec![(2, 5, "")]);
        assert_eq!(bullet_edits("☑ ", "☑"), vec![(0, 3, "")]);
        assert_eq!(bullet_edits("• ", "•"), vec![(0, 3, "")]);
    }

    #[test]
    fn ordinary_typing_changes_nothing() {
        assert_eq!(bullet_edits("ab", "abc"), vec![]);
        assert_eq!(bullet_edits("plain", "plain\n"), vec![]);
    }

    #[test]
    fn typing_over_a_whole_row_keeps_its_box() {
        assert_eq!(bullet_edits("☐ abc", "x"), vec![(0, 0, "☐ ")]);
        assert_eq!(bullet_edits("☑ abc\nz", "x\nz"), vec![(0, 0, "☑ ")]);
    }

    #[test]
    fn editing_the_text_after_a_box_changes_nothing_extra() {
        assert_eq!(bullet_edits("☐ abc", "☐ x"), vec![]);
        assert_eq!(bullet_edits("☐ a", "☐a"), vec![]);
    }

    #[test]
    fn titles_are_short_and_plain() {
        assert_eq!(super::title(""), "Blank sticky");
        assert_eq!(super::title("\n  \n"), "Blank sticky");
        assert_eq!(super::title("• call mom back:"), "Call mom back");
        assert_eq!(super::title("☐ buy milk\n☑ eggs"), "Buy milk");
        assert_eq!(super::title("## Launch plan\nstuff"), "Launch plan");
        assert_eq!(
            super::title("https://www.figma.com/design/abc?node-id=1"),
            "figma.com"
        );
        assert_eq!(
            super::title("remember to ask Dana about the quarterly numbers before Friday"),
            "Remember to ask Dana about…"
        );
    }

    #[test]
    fn preview_and_progress_come_from_the_rest_of_the_note() {
        let text = "\nGroceries\n☐ milk\n\n☑ eggs\n☐ bread";
        assert_eq!(super::preview(text), "milk · eggs · bread");
        assert_eq!(super::progress(text), Some((1, 3)));
        assert_eq!(super::progress("just words"), None);
    }

    #[test]
    fn ticked_items_split_off_into_the_completed_list_and_back() {
        let text = "Groceries\n☑ milk\n☐ bread\n☑ eggs";
        let (open, done) = split_completed(text);
        assert_eq!(open, "Groceries\n☐ bread");
        assert_eq!(done, vec!["milk".to_owned(), "eggs".to_owned()]);
        let saved = join_completed(&open, &done);
        assert_eq!(saved, "Groceries\n☐ bread\n☑ milk\n☑ eggs");
        assert_eq!(split_completed(&saved), (open, done));
        assert_eq!(join_completed("", &["a".to_owned()]), "☑ a");
        assert_eq!(join_completed("note", &[]), "note");
    }

    #[test]
    fn ticked_lines_are_removed_with_their_newline() {
        let text = "a\n☑ b\n☐ c\n☑ d";
        let removals = ticked_line_removals(text);
        assert_eq!(removals[0], (2..8, "b".to_owned()));
        assert_eq!(removals[1], (13..19, "d".to_owned()));
        let mut left = text.to_owned();
        for (range, _) in removals.into_iter().rev() {
            left.replace_range(range, "");
        }
        assert_eq!(left, "a\n☐ c");
    }

    #[test]
    fn tab_indents_list_lines_even_before_any_text() {
        use super::list_indent_edits;
        assert_eq!(
            list_indent_edits("a\n☐ ", 4..4, false),
            Some(vec![(2..2, "    ".to_owned())])
        );
        assert_eq!(
            list_indent_edits("• ", 4..4, false),
            Some(vec![(0..0, "    ".to_owned())])
        );
        assert_eq!(
            list_indent_edits("1. x", 3..3, false),
            Some(vec![(0..0, "    ".to_owned())])
        );
        assert_eq!(
            list_indent_edits("    ☐ x", 9..9, true),
            Some(vec![(0..4, String::new())])
        );
        assert_eq!(list_indent_edits("plain", 2..2, false), None);
    }

    #[test]
    fn indented_items_keep_their_boxes_and_carry_their_indent() {
        let text = "☐ a\n    ☐ b\n    ☑ c";
        assert_eq!(checkboxes(text), vec![(0, false), (10, false), (20, true)]);
        assert_eq!(
            bullet_edits("    ☐ b", "    ☐ b\n"),
            vec![(10, 10, "    ☐ ")]
        );
        assert_eq!(bullet_edits("    [] ", "    [] x"), vec![(4, 7, "☐ ")]);
        assert_eq!(bullet_edits("1. a", "1. a\n"), vec![(5, 5, "2. ")]);
        assert_eq!(bullet_edits("    • ", "    • \n"), vec![(0, 9, "• ")]);
        let (open, done) = split_completed(text);
        assert_eq!(open, "☐ a\n    ☐ b");
        assert_eq!(done, vec!["c".to_owned()]);
    }

    #[test]
    fn italic_and_strike_runs_are_found() {
        let runs = super::styled_runs("<i>a</i> ~~b~~");
        assert_eq!(runs[0].mark, super::Mark::Italic);
        assert_eq!(runs[1].mark, super::Mark::Strike);
        assert_eq!(super::strip_marks("<i>a</i> ~~b~~"), "a b");
    }

    #[test]
    fn checkboxes_and_checked_lines_are_found_by_line() {
        let text = "☐ open\nnote\n☑ done";
        assert_eq!(checkboxes(text), vec![(0, false), (14, true)]);
        assert_eq!(checked_lines(text), vec![14..22]);
    }
}

#[cfg(target_os = "macos")]
mod windows {
    #[cfg(test)]
    mod editor_tests {
        use super::StickyView;
        use gpui::{Focusable as _, TestAppContext, VisualTestContext};

        fn init(cx: &mut TestAppContext) {
            cx.update(|cx| {
                let settings = settings::SettingsStore::test(cx);
                cx.set_global(settings);
                theme_settings::init(theme::LoadThemes::JustBase, cx);
                editor::init(cx);
                // The real macOS keymap, so a shortcut the editor already
                // binds (⌘U, ⌘I, Tab) can't silently win over the sticky's.
                let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
                    "keymaps/default-macos.json",
                    cx,
                )
                .unwrap();
                cx.bind_keys(bindings);
            });
        }

        fn open<'a>(
            text: &str,
            cx: &'a mut TestAppContext,
        ) -> (gpui::Entity<StickyView>, &'a mut VisualTestContext) {
            let sticky = super::super::Sticky {
                id: 1,
                text: text.into(),
                shown: true,
                x: 0.,
                y: 0.,
                width: 240.,
                height: 240.,
                edited: None,
                archived: false,
                color: None,
            };
            let (view, cx) = cx.add_window_view(|window, cx| StickyView::new(sticky, window, cx));
            cx.run_until_parked();
            (view, cx)
        }

        fn text_and_cursor(
            view: &gpui::Entity<StickyView>,
            cx: &mut VisualTestContext,
        ) -> (String, usize) {
            view.update_in(cx, |view, _, cx| {
                view.editor.update(cx, |editor, cx| {
                    let text = editor.text(cx);
                    let snapshot = editor.display_snapshot(cx);
                    let cursor = editor
                        .selections
                        .newest::<editor::MultiBufferOffset>(&snapshot)
                        .head()
                        .0;
                    (text, cursor)
                })
            })
        }

        #[gpui::test]
        fn enter_after_a_checkbox_puts_the_cursor_after_a_new_box(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("☐ milk", cx);
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
                view.editor.update(cx, |editor, cx| {
                    editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
                });
            });
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            cx.simulate_input("eggs");
            cx.run_until_parked();
            let (text, cursor) = text_and_cursor(&view, cx);
            assert_eq!(text, "☐ milk\n☐ eggs");
            assert_eq!(cursor, text.len());
        }

        /// Enter on an item with more lines below it, including a blank one.
        #[gpui::test]
        fn enter_mid_list_carries_the_box_and_the_bullet(cx: &mut TestAppContext) {
            init(cx);
            for (start, typed, end) in [
                ("☐ milk\nbread", "eggs", "☐ milk\n☐ eggs\nbread"),
                ("☐ milk\n", "eggs", "☐ milk\n☐ eggs\n"),
                ("☐ milk\n\n☐ jam", "eggs", "☐ milk\n☐ eggs\n\n☐ jam"),
                ("• one\n\ntwo", "more", "• one\n• more\n\ntwo"),
            ] {
                let (view, cx) = open(start, cx);
                view.update_in(cx, |view, window, cx| {
                    window.focus(&view.editor.focus_handle(cx), cx);
                    view.editor.update(cx, |editor, cx| {
                        editor.move_to_beginning(&editor::actions::MoveToBeginning, window, cx);
                        editor.move_to_end_of_line(&Default::default(), window, cx);
                    });
                });
                cx.simulate_keystrokes("enter");
                cx.run_until_parked();
                cx.simulate_input(typed);
                cx.run_until_parked();
                let (text, _) = text_and_cursor(&view, cx);
                assert_eq!(text, end, "starting from {start:?}");
            }
        }

        /// Where the caret is painted with it at byte `offset`, from left.
        /// Unlike the editor's text measure, this counts how wide each fold
        /// is really drawn.
        fn x_at(view: &gpui::Entity<StickyView>, offset: usize, cx: &mut VisualTestContext) -> f32 {
            use workspace::item::Item as _;
            view.update_in(cx, |view, window, cx| {
                view.editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections
                            .select_ranges([editor::MultiBufferOffset(offset)
                                ..editor::MultiBufferOffset(offset)])
                    });
                });
            });
            // Paint twice: a fold learns its drawn width on the first paint.
            for _ in 0..2 {
                cx.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                cx.run_until_parked();
            }
            view.update_in(cx, |view, _, cx| {
                f32::from(view.editor.read(cx).pixel_position_of_cursor(cx).unwrap().x)
            })
        }

        fn select(
            view: &gpui::Entity<StickyView>,
            range: std::ops::Range<usize>,
            cx: &mut VisualTestContext,
        ) {
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
                view.editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([editor::MultiBufferOffset(range.start)
                            ..editor::MultiBufferOffset(range.end)])
                    });
                });
            });
            cx.run_until_parked();
        }

        #[gpui::test]
        fn sticky_returns_exit_bold_and_backspace_removes_visible_letters(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("", cx);
            select(&view, 0..0, cx);
            cx.simulate_keystrokes("cmd-b");
            cx.simulate_input("Christmas Week");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**Christmas Week**");
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert_eq!(
                text_and_cursor(&view, cx),
                ("**Christmas Week**\n".into(), 19)
            );
            cx.simulate_input("Tuesday");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**Christmas Week**\nTuesday");
            select(&view, 18..18, cx);
            cx.simulate_keystrokes("backspace backspace backspace");
            cx.run_until_parked();
            assert_eq!(
                text_and_cursor(&view, cx),
                ("**Christmas W**\nTuesday".into(), 13)
            );
            cx.simulate_input("ork");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**Christmas Work**\nTuesday");
        }

        #[gpui::test]
        fn sticky_word_and_line_deletion_preserve_paired_marks(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("**Christmas Week**\n**New Year**", cx);
            select(&view, 18..18, cx);
            cx.simulate_keystrokes("alt-backspace");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**Christmas **\n**New Year**");
            cx.simulate_keystrokes("cmd-backspace");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "\n**New Year**");
            select(&view, 1..1, cx);
            cx.simulate_keystrokes("alt-delete");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "\n** Year**");
            cx.simulate_keystrokes("cmd-delete");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "\n");
        }

        #[gpui::test]
        fn sticky_split_marks_undo_and_rejoin(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("**abcd**", cx);
            select(&view, 4..4, cx);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx), ("**ab**\n**cd**".into(), 9));
            cx.simulate_keystrokes("cmd-z");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**abcd**");
            cx.simulate_keystrokes("cmd-shift-z");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**ab**\n**cd**");
            select(&view, 9..9, cx);
            cx.simulate_keystrokes("backspace");
            cx.run_until_parked();
            assert_eq!(
                super::super::strip_marks(&text_and_cursor(&view, cx).0),
                "abcd"
            );
        }

        #[gpui::test]
        fn sticky_delete_from_before_bold_and_remove_last_grapheme(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("**a👩🏽‍💻**", cx);
            select(&view, 0..0, cx);
            cx.simulate_keystrokes("delete");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "**👩🏽‍💻**");
            let end = "**👩🏽‍💻**".len();
            select(&view, end..end, cx);
            cx.simulate_keystrokes("backspace");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx), ("".into(), 0));
        }

        #[gpui::test]
        fn bold_typed_after_command_b_hides_its_markers(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("", cx);
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
            });
            cx.simulate_input("Buy ");
            cx.simulate_keystrokes("cmd-b");
            cx.run_until_parked();
            cx.simulate_input("milk");
            cx.run_until_parked();
            cx.simulate_keystrokes("cmd-b");
            cx.run_until_parked();
            cx.simulate_input(" now");
            cx.run_until_parked();
            let (text, _) = text_and_cursor(&view, cx);
            assert_eq!(text, "Buy **milk** now");
            // The markers take no room: "milk" starts where "**" does, and
            // " now" where the closing "**" does.
            assert_eq!(x_at(&view, 4, cx), x_at(&view, 6, cx));
            assert_eq!(x_at(&view, 10, cx), x_at(&view, 12, cx));
            assert!(x_at(&view, 6, cx) < x_at(&view, 10, cx));
        }

        #[gpui::test]
        fn scrolling_pins_the_title_and_click_returns_to_the_editable_line(
            cx: &mut TestAppContext,
        ) {
            use gpui::{point, px};
            init(cx);
            let note = format!("Week ending Friday\n\n{}", "☐ Review\n".repeat(25));
            let (view, cx) = open(&note, cx);
            cx.simulate_resize(gpui::size(px(340.), px(240.)));
            cx.run_until_parked();
            assert!(cx.debug_bounds("sticky-pinned-title").is_none());
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: point(px(100.), px(155.)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-100.))),
                modifiers: Default::default(),
                touch_phase: gpui::TouchPhase::Moved,
            });
            cx.run_until_parked();
            let bounds = cx
                .debug_bounds("sticky-pinned-title")
                .expect("visible title");
            cx.simulate_click(bounds.center(), Default::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("sticky-pinned-title").is_none());
            assert_eq!(text_and_cursor(&view, cx).0, note);
        }

        #[gpui::test]
        fn bold_heading_above_a_checkbox_keeps_the_caret_off_the_next_row(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("Send to Alex:\n☐ Video", cx);
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
                view.editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            editor::MultiBufferOffset(0)..editor::MultiBufferOffset(14)
                        ])
                    });
                });
            });
            cx.run_until_parked();
            view.read_with(cx, |view, cx| {
                assert_eq!(
                    view.editor.read(cx).cursor_color().map(|color| color.a),
                    Some(0.)
                )
            });
            cx.simulate_keystrokes("cmd-b");
            cx.run_until_parked();
            assert_eq!(
                text_and_cursor(&view, cx),
                ("**Send to Alex:**\n☐ Video".into(), 15)
            );
            cx.simulate_keystrokes("cmd-b");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "Send to Alex:\n☐ Video");
        }

        #[gpui::test]
        fn command_u_underlines_the_selection_and_undoes(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("call mom", cx);
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
                view.editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([
                            editor::MultiBufferOffset(5)..editor::MultiBufferOffset(8)
                        ])
                    });
                });
            });
            cx.simulate_keystrokes("cmd-u");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx), ("call <u>mom</u>".into(), 11));
            assert_eq!(x_at(&view, 5, cx), x_at(&view, 8, cx));
            cx.simulate_keystrokes("cmd-u");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "call mom");
        }

        #[gpui::test]
        fn command_i_and_command_s_italicise_and_strike(cx: &mut TestAppContext) {
            for (keys, expected) in [
                ("cmd-i", "call <i>mom</i>"),
                ("cmd-s", "call ~~mom~~"),
                ("cmd-b", "call **mom**"),
            ] {
                init(cx);
                let (view, cx) = open("call mom", cx);
                view.update_in(cx, |view, window, cx| {
                    window.focus(&view.editor.focus_handle(cx), cx);
                    view.editor.update(cx, |editor, cx| {
                        editor.change_selections(Default::default(), window, cx, |selections| {
                            selections.select_ranges([
                                editor::MultiBufferOffset(5)..editor::MultiBufferOffset(8)
                            ])
                        });
                    });
                });
                cx.simulate_keystrokes(keys);
                cx.run_until_parked();
                assert_eq!(text_and_cursor(&view, cx).0, expected, "{keys}");
            }
        }

        /// Tab on an empty checkbox indents it; Shift-Tab brings it back.
        #[gpui::test]
        fn tab_indents_an_empty_checkbox(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("☐ milk", cx);
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
                view.editor.update(cx, |editor, cx| {
                    editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
                });
            });
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx), ("☐ milk\n    ☐ ".into(), 17));
            cx.simulate_input("eggs");
            cx.run_until_parked();
            cx.simulate_keystrokes("shift-tab");
            cx.run_until_parked();
            assert_eq!(text_and_cursor(&view, cx).0, "☐ milk\n☐ eggs");
        }

        /// Enter at the very start of a plain line under a checkbox only
        /// moves that line down: no box appears on the line it opens.
        #[gpui::test]
        fn enter_before_a_plain_line_adds_no_box(cx: &mut TestAppContext) {
            init(cx);
            let (view, cx) = open("☐ milk\nbread", cx);
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.editor.focus_handle(cx), cx);
                view.editor.update(cx, |editor, cx| {
                    editor.move_to_end(&editor::actions::MoveToEnd, window, cx);
                    editor.move_to_beginning_of_line(&Default::default(), window, cx);
                });
            });
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            let (text, _) = text_and_cursor(&view, cx);
            assert_eq!(text, "☐ milk\n\nbread");
        }
    }

    use editor::{Editor, EditorEvent};
    use gpui::{
        AnyWindowHandle, App, AppContext as _, Bounds, Context, CursorStyle, DispatchPhase, Entity,
        Focusable as _, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
        Point, Size, Stateful, Subscription, TextStyleRefinement, Window,
        WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, point, px,
        rgb, size, svg,
    };
    use settings::Settings as _;
    use ui::prelude::*;
    use util::ResultExt as _;

    use std::time::Duration;

    use gpui::{Animation, AnimationExt as _};

    use editor::{
        Anchor, FoldPlaceholder, MultiBufferOffset, ToOffset as _,
        display_map::{Crease, HighlightKey},
    };
    use gpui::Task;
    use std::{ops::Range, sync::Arc};

    use crate::sticky_links;

    use std::{cell::Cell, rc::Rc};

    /// One checkbox line as drawn: where its box sits and the band of the
    /// note it fills, for dragging rows into a new order.
    #[derive(Clone, Copy)]
    struct BoxRow {
        line: usize,
        top: Pixels,
        bottom: Pixels,
        middle: Point<Pixels>,
    }

    /// A checkbox row being dragged to a new place.
    struct RowDrag {
        line: usize,
        words: SharedString,
        /// Where the pointer held the row, from the row's top.
        grab: Pixels,
        pointer: Pixels,
        height: Pixels,
        /// The drop slot last drawn and where its line was, so the line
        /// glides to the next slot instead of jumping.
        slot: Option<(usize, Pixels)>,
        slot_from: Pixels,
    }

    const DROP_GLIDE: Duration = Duration::from_millis(140);

    /// How long a ticked box stays in place, showing its tick, before it
    /// moves down to the Completed list.
    const TICK_LINGER: Duration = Duration::from_millis(450);
    use gpui::{HighlightStyle, KeyDownEvent, SharedString, StrikethroughStyle};

    use cocoa::{
        base::{YES, id, nil},
        foundation::{NSPoint, NSRect},
    };
    use objc::{class, msg_send, sel, sel_impl};
    use raw_window_handle::RawWindowHandle;

    use super::{Sticky, bullet_edits_at};

    /// Which side or corner of the note is being dragged to resize it.
    #[derive(Clone, Copy, PartialEq)]
    enum Edge {
        Left,
        Right,
        Bottom,
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
    }

    impl Edge {
        fn left(self) -> bool {
            matches!(self, Edge::Left | Edge::TopLeft | Edge::BottomLeft)
        }
        fn right(self) -> bool {
            matches!(self, Edge::Right | Edge::TopRight | Edge::BottomRight)
        }
        fn top(self) -> bool {
            matches!(self, Edge::TopLeft | Edge::TopRight)
        }
        fn bottom(self) -> bool {
            matches!(self, Edge::Bottom | Edge::BottomLeft | Edge::BottomRight)
        }
        fn cursor(self) -> CursorStyle {
            match self {
                Edge::Left | Edge::Right => CursorStyle::ResizeLeftRight,
                Edge::Bottom => CursorStyle::ResizeUpDown,
                Edge::TopRight | Edge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
                Edge::TopLeft | Edge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            }
        }
    }

    /// Shows `style`'s cursor right away, or the arrow for none. gpui only
    /// sets the cursor of the key window, and a note is a panel that never
    /// becomes key, so its resize cursors are set here instead.
    fn set_native_cursor(style: Option<CursorStyle>) {
        // SAFETY: called on the main thread from event handlers; these are
        // the class methods gpui itself uses for the same styles.
        unsafe {
            let cursor: id = match style {
                Some(CursorStyle::ResizeLeftRight) => {
                    msg_send![class!(NSCursor), resizeLeftRightCursor]
                }
                Some(CursorStyle::ResizeUpDown) => msg_send![class!(NSCursor), resizeUpDownCursor],
                Some(CursorStyle::ResizeUpLeftDownRight) => {
                    msg_send![class!(NSCursor), _windowResizeNorthWestSouthEastCursor]
                }
                Some(CursorStyle::ResizeUpRightDownLeft) => {
                    msg_send![class!(NSCursor), _windowResizeNorthEastSouthWestCursor]
                }
                _ => msg_send![class!(NSCursor), arrowCursor],
            };
            if cursor != nil {
                let _: () = msg_send![cursor, set];
            }
        }
    }

    /// A resize in progress, in AppKit's global, bottom-up coordinates.
    #[derive(Clone, Copy)]
    struct Resize {
        edge: Edge,
        mouse: NSPoint,
        frame: NSRect,
    }

    fn ns_window_of(window: &Window) -> Option<id> {
        let RawWindowHandle::AppKit(appkit) =
            raw_window_handle::HasWindowHandle::window_handle(window)
                .ok()?
                .as_raw()
        else {
            return None;
        };
        let view = appkit.ns_view.as_ptr() as id;
        // SAFETY: the view belongs to a live gpui window.
        let ns_window: id = unsafe { msg_send![view, window] };
        (ns_window != nil).then_some(ns_window)
    }

    fn mouse_location() -> NSPoint {
        // SAFETY: mouseLocation is a class method with no preconditions.
        unsafe { msg_send![class!(NSEvent), mouseLocation] }
    }

    /// The note's frame for the mouse at `mouse`, keeping the opposite
    /// edges where they were.
    fn resized_frame(resize: Resize, mouse: NSPoint) -> NSRect {
        let start = resize.frame;
        let (min_width, min_height) = (
            f64::from(f32::from(MINIMUM_SIZE.width)),
            f64::from(f32::from(MINIMUM_SIZE.height)),
        );
        let dx = mouse.x - resize.mouse.x;
        // AppKit's y grows upward, so dragging down is a negative change.
        let down = resize.mouse.y - mouse.y;
        let mut frame = start;
        if resize.edge.right() {
            frame.size.width = (start.size.width + dx).max(min_width);
        }
        if resize.edge.left() {
            frame.size.width = (start.size.width - dx).max(min_width);
            frame.origin.x = start.origin.x + start.size.width - frame.size.width;
        }
        if resize.edge.bottom() {
            frame.size.height = (start.size.height + down).max(min_height);
            frame.origin.y = start.origin.y + start.size.height - frame.size.height;
        }
        // AppKit measures from the bottom, so growing the top keeps the
        // origin where it is.
        if resize.edge.top() {
            frame.size.height = (start.size.height - down).max(min_height);
        }
        frame
    }

    /// How far the pointer must travel with the button down before a press
    /// on the grip becomes a drag.
    const DRAG_DISTANCE: f32 = 4.;
    /// The strip along the top that drags the note; the text never sits there.
    const GRIP_HEIGHT: f32 = 14.;
    /// The square in the bottom-right corner that resizes the note.
    const RESIZE_HANDLE: f32 = 28.;
    /// The top corners resize too; they are kept small so the grip between
    /// them still moves the note.
    const TOP_CORNER: f32 = 18.;
    /// How thick the resizable strip along each side is.
    const RESIZE_EDGE: f32 = 10.;
    const MINIMUM_SIZE: Size<Pixels> = Size {
        width: px(140.),
        height: px(90.),
    };
    const INK: u32 = 0x2b2b2b;
    /// Ink for a body too dark for [`INK`].
    const LIGHT_INK: u32 = 0xf3f0e8;

    pub fn sync(cx: &mut App) {
        // Stickies live only while the avatar is on screen.
        let avatar_up = crate::quick_capture::avatar_showing(cx);
        let wanted: Vec<Sticky> = super::list(cx)
            .into_iter()
            .filter(|sticky| avatar_up && sticky.shown && !sticky.archived)
            .collect();
        let open = open_windows(cx);
        for (id, handle) in &open {
            if !wanted.iter().any(|sticky| sticky.id == *id) {
                handle
                    .update(cx, |_, window, _| window.remove_window())
                    .log_err();
            }
        }
        for sticky in wanted {
            if !open.iter().any(|(id, _)| *id == sticky.id) {
                open_sticky(sticky, cx);
            }
        }
    }

    /// Raises one open sticky and puts the cursor at the end of its text.
    pub fn bring_forward(id: u64, cx: &mut App) {
        let Some((_, handle)) = open_windows(cx).into_iter().find(|(open, _)| *open == id) else {
            return;
        };
        let Some(handle) = handle.downcast::<StickyView>() else {
            return;
        };
        handle
            .update(cx, |view, window, cx| {
                window.activate_window();
                view.editor.update(cx, |editor, cx| {
                    editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
                });
                window.focus(&view.editor.focus_handle(cx), cx);
            })
            .log_err();
    }

    pub fn refresh(cx: &mut App) {
        for (_, handle) in open_windows(cx) {
            let Some(handle) = handle.downcast::<StickyView>() else {
                continue;
            };
            handle
                .update(cx, |view, window, cx| {
                    let id = view.id;
                    view.editor
                        .update(cx, |editor, cx| strike_checked(editor, id, cx));
                    cx.notify();
                    window.refresh();
                })
                .log_err();
        }
    }

    fn open_windows(cx: &mut App) -> Vec<(u64, AnyWindowHandle)> {
        cx.windows()
            .into_iter()
            .filter_map(|window| {
                let handle = window.downcast::<StickyView>()?;
                let id = handle.read(cx).ok()?.id;
                Some((id, window))
            })
            .collect()
    }

    fn open_sticky(sticky: Sticky, cx: &mut App) {
        let bounds = Bounds {
            origin: point(px(sticky.x), px(sticky.y)),
            size: size(px(sticky.width), px(sticky.height)),
        };
        let display = cx.primary_display().map(|display| display.id());
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: true,
                display_id: display,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| StickyView::new(sticky, window, cx)),
        )
        .log_err();
    }

    /// The ink for the note's text on its paper.
    fn ink(id: u64, cx: &App) -> Hsla {
        let color: Hsla = rgb(super::swatch_by_id(id, cx)).into();
        rgb(if color.l < 0.3 { LIGHT_INK } else { INK }).into()
    }

    /// Greys out and strikes through each checked line.
    fn strike_checked(editor: &mut Editor, id: u64, cx: &mut Context<Editor>) {
        let text = editor.text(cx);
        let buffer = editor.buffer().read(cx).snapshot(cx);
        let ranges = super::checked_lines(&text)
            .into_iter()
            .map(|range| {
                // The words only: the box itself is drawn separately.
                let indent = super::indent_of(&text[range.clone()]);
                let start = (range.start + indent + super::CHECKED.len()).min(range.end);
                buffer.anchor_before(MultiBufferOffset(start))
                    ..buffer.anchor_before(MultiBufferOffset(range.end))
            })
            .collect::<Vec<_>>();
        // The box characters stay in the text but are drawn over with
        // proper checkboxes, so they are made invisible.
        let glyphs = super::checkboxes(&text)
            .into_iter()
            .map(|(offset, _)| {
                buffer.anchor_before(MultiBufferOffset(offset))
                    ..buffer.anchor_before(MultiBufferOffset(offset + super::BOX.trim_end().len()))
            })
            .collect::<Vec<_>>();
        editor.clear_highlights(HighlightKey::BrainzStickyBoxes, cx);
        editor.highlight_text(
            HighlightKey::BrainzStickyBoxes,
            glyphs,
            HighlightStyle {
                color: Some(rgb(super::swatch_by_id(id, cx)).into()),
                ..Default::default()
            },
            cx,
        );
        // Bold and underlined words; their markers are folded away.
        let runs = super::styled_runs(&text);
        for (key, mark, style) in [
            (
                HighlightKey::BrainzStickyBold,
                super::Mark::Bold,
                HighlightStyle {
                    font_weight: Some(gpui::FontWeight::BOLD),
                    ..Default::default()
                },
            ),
            (
                HighlightKey::BrainzStickyItalic,
                super::Mark::Italic,
                HighlightStyle {
                    font_style: Some(gpui::FontStyle::Italic),
                    ..Default::default()
                },
            ),
            (
                HighlightKey::BrainzStickyStrike,
                super::Mark::Strike,
                HighlightStyle {
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(ink(id, cx)),
                    }),
                    ..Default::default()
                },
            ),
            (
                HighlightKey::BrainzStickyUnderline,
                super::Mark::Underline,
                HighlightStyle {
                    underline: Some(gpui::UnderlineStyle {
                        thickness: px(1.),
                        color: Some(ink(id, cx)),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ),
        ] {
            let ranges = runs
                .iter()
                .filter(|run| run.mark == mark && !run.inner.is_empty())
                .map(|run| {
                    buffer.anchor_after(MultiBufferOffset(run.inner.start))
                        ..buffer.anchor_before(MultiBufferOffset(run.inner.end))
                })
                .collect::<Vec<_>>();
            editor.clear_highlights(key, cx);
            editor.highlight_text(key, ranges, style, cx);
        }
        let faded = ink(id, cx).opacity(0.5);
        editor.clear_highlights(HighlightKey::Editor, cx);
        editor.highlight_text(
            HighlightKey::Editor,
            ranges,
            HighlightStyle {
                color: Some(faded),
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(faded),
                }),
                ..Default::default()
            },
            cx,
        );
    }

    /// A link drawn as a chip: the site's logo and the name of what it
    /// points to. Clicking it opens the link.
    fn chip_placeholder(link: String, name: Option<String>, id: u64) -> FoldPlaceholder {
        FoldPlaceholder {
            render: Arc::new(move |fold_id, _, cx| {
                sticky_links::chip(fold_id, &link, name.as_deref(), ink(id, cx))
            }),
            constrain_width: false,
            merge_adjacent: false,
            ..Default::default()
        }
    }

    fn group_name(id: u64) -> SharedString {
        SharedString::from(format!("brainz-sticky-{id}"))
    }

    /// One sticky note: a grip to drag by, the text, and edges to resize by.
    pub struct StickyView {
        id: u64,
        editor: Entity<Editor>,
        scroll: gpui::ScrollHandle,
        grip_pressed_at: Option<Point<Pixels>>,
        /// The text as of the last edit, to tell an Enter from other typing.
        last_text: String,
        /// Words of the ticked items, most recently ticked first.
        completed: Vec<String>,
        completed_open: bool,
        /// Links folded into chips.
        chips: Vec<Range<Anchor>>,
        row_drag: Option<RowDrag>,
        /// Where the text sits in the window, to place a dragged row.
        text_origin: Rc<Cell<Point<Pixels>>>,
        resize: Option<Resize>,
        _sweep: Option<Task<()>>,
        _edits: Subscription,
        _moved: Subscription,
    }

    impl StickyView {
        fn new(sticky: Sticky, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let id = sticky.id;
            let (open_text, completed) = super::split_completed(&sticky.text);
            let editor = cx.new(|cx| {
                // Auto-height keeps the background see-through and the text
                // soft-wrapped, with no gutter, line numbers or scrollbars.
                // The saved text goes in as the buffer's starting text, not
                // as an edit, so undo can never go back to an empty note.
                let buffer = cx.new(|cx| language::Buffer::local(open_text.as_str(), cx));
                let buffer = cx.new(|cx| editor::MultiBuffer::singleton(buffer, cx));
                let mut editor = Editor::new(
                    editor::EditorMode::AutoHeight {
                        min_lines: 1,
                        max_lines: None,
                    },
                    buffer,
                    None,
                    window,
                    cx,
                );
                editor.set_show_gutter(false, cx);
                editor.set_show_line_numbers(false, cx);
                editor.set_show_vertical_scrollbar(false, cx);
                editor.set_show_horizontal_scrollbar(false, cx);
                editor.set_show_indent_guides(false, cx);
                editor.set_show_git_diff_gutter(false, cx);
                editor.set_show_code_actions(false, cx);
                editor.set_show_runnables(false, cx);
                editor.set_show_breakpoints(false, cx);
                editor.set_show_wrap_guides(false, cx);
                editor.set_soft_wrap();
                editor.set_note_arrows(true);
                editor.set_placeholder_text("Write a note…", window, cx);
                editor
            });
            let edits = cx.subscribe_in(
                &editor,
                window,
                move |this, editor, event: &EditorEvent, window, cx| {
                    if matches!(
                        event,
                        EditorEvent::SelectionsChanged { .. } | EditorEvent::BufferEdited
                    ) {
                        cx.notify();
                    }
                    if matches!(event, EditorEvent::BufferEdited) {
                        let text = editor.read(cx).text(cx);
                        let previous = std::mem::replace(&mut this.last_text, text.clone());
                        super::set_text(id, super::join_completed(&text, &this.completed), cx);
                        let cursor = editor.update(cx, |editor, cx| {
                            let snapshot = editor.display_snapshot(cx);
                            editor
                                .selections
                                .newest::<MultiBufferOffset>(&snapshot)
                                .head()
                                .0
                        });
                        let edits = bullet_edits_at(&previous, &text, Some(cursor));
                        // A paste arrives as one big edit; typed links only
                        // become chips once something follows them.
                        let pasted = text.len() >= previous.len() + 10;
                        // Deferred: the edit raises BufferEdited itself, and
                        // this event is still inside the editor's update.
                        let editor = editor.clone();
                        cx.defer_in(window, move |this, window, cx| {
                            this.fold_links(pasted, window, cx);
                            this.fold_marks(window, cx);
                            editor.update(cx, |editor, cx| {
                                if !edits.is_empty() {
                                    editor.edit(
                                        edits.into_iter().rev().map(|(start, end, replacement)| {
                                            (
                                                editor::MultiBufferOffset(start)
                                                    ..editor::MultiBufferOffset(end),
                                                replacement,
                                            )
                                        }),
                                        cx,
                                    );
                                }
                                strike_checked(editor, id, cx);
                            });
                        });
                    }
                },
            );
            // Where it is dragged to, and how it is sized, is remembered.
            let moved = cx.observe_window_bounds(window, move |_, window, cx| {
                let bounds = window.bounds();
                super::set_place(
                    id,
                    f32::from(bounds.origin.x),
                    f32::from(bounds.origin.y),
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                    cx,
                );
            });
            let styled = editor.clone();
            cx.defer_in(window, move |this, window, cx| {
                styled.update(cx, |editor, cx| strike_checked(editor, id, cx));
                this.fold_links(true, window, cx);
                this.fold_marks(window, cx);
            });
            Self {
                id,
                editor,
                scroll: gpui::ScrollHandle::new(),
                grip_pressed_at: None,
                last_text: open_text,
                completed,
                completed_open: false,
                chips: Vec::new(),
                row_drag: None,
                text_origin: Rc::new(Cell::new(Point::default())),
                resize: None,
                _sweep: None,
                _edits: edits,
                _moved: moved,
            }
        }

        /// Ticks or unticks the box whose character starts at `offset`.
        fn toggle_box(&mut self, offset: usize, cx: &mut Context<Self>) {
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let Some(checked) = super::checkboxes(&text)
                    .into_iter()
                    .find_map(|(at, checked)| (at == offset).then_some(checked))
                else {
                    return;
                };
                let glyph = if checked { "☐" } else { "☑" };
                editor.edit(
                    [(
                        MultiBufferOffset(offset)..MultiBufferOffset(offset + "☐".len()),
                        glyph,
                    )],
                    cx,
                );
            });
            self._sweep = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK_LINGER).await;
                this.update(cx, |this, cx| this.sweep_ticked(cx)).log_err();
            }));
        }

        /// Moves every ticked line out of the text into the Completed list.
        fn sweep_ticked(&mut self, cx: &mut Context<Self>) {
            let text = self.editor.read(cx).text(cx);
            let removals = super::ticked_line_removals(&text);
            if removals.is_empty() {
                return;
            }
            // Newest first; lines lower in the note were ticked no earlier.
            for (_, words) in &removals {
                self.completed.insert(0, words.clone());
            }
            self.editor.update(cx, |editor, cx| {
                editor.edit(
                    removals.into_iter().rev().map(|(range, _)| {
                        (
                            MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                            "",
                        )
                    }),
                    cx,
                );
            });
            cx.notify();
        }

        /// Unticks a completed item: it goes back after the last open box.
        fn untick(&mut self, index: usize, cx: &mut Context<Self>) {
            if index >= self.completed.len() {
                return;
            }
            let words = self.completed.remove(index);
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let last_box_end = super::checkboxes(&text)
                    .into_iter()
                    .rfind(|(_, checked)| !checked)
                    .map(|(start, _)| {
                        start + text[start..].find('\n').unwrap_or(text.len() - start)
                    });
                let (at, line) = match last_box_end {
                    Some(end) => (end, format!("\n{}{words}", super::BOX)),
                    None if text.is_empty() => (0, format!("{}{words}", super::BOX)),
                    None => (text.len(), format!("\n{}{words}", super::BOX)),
                };
                editor.edit([(MultiBufferOffset(at)..MultiBufferOffset(at), line)], cx);
            });
            cx.notify();
        }

        /// Deletes a completed item for good.
        fn forget_completed(&mut self, index: usize, cx: &mut Context<Self>) {
            if index >= self.completed.len() {
                return;
            }
            self.completed.remove(index);
            let text = self.editor.read(cx).text(cx);
            super::set_text(self.id, super::join_completed(&text, &self.completed), cx);
            cx.notify();
        }

        /// Clicking empty space in the note puts the cursor where the next
        /// words go, so the blinking cursor always shows where typing lands.
        fn focus_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            window.activate_window();
            window.focus(&self.editor.focus_handle(cx), cx);
            self.editor.update(cx, |editor, cx| {
                editor.move_to_end(&editor::actions::MoveToEnd, window, cx)
            });
        }

        /// Hides the `**` and `<u>` markers around bold and underlined words.
        /// They are folded again from scratch after every edit.
        fn fold_marks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            struct MarkFold;
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let buffer = editor.buffer().read(cx).snapshot(cx);
                editor.remove_folds_with_type(
                    &[MultiBufferOffset(0)..MultiBufferOffset(text.len())],
                    std::any::TypeId::of::<MarkFold>(),
                    false,
                    cx,
                );
                let creases = super::styled_runs(&text)
                    .into_iter()
                    .flat_map(|run| [run.open, run.close])
                    .map(|range| {
                        Crease::inline(
                            buffer.anchor_after(MultiBufferOffset(range.start))
                                ..buffer.anchor_before(MultiBufferOffset(range.end)),
                            FoldPlaceholder {
                                render: Arc::new(|_, _, _| gpui::Empty.into_any_element()),
                                constrain_width: false,
                                merge_adjacent: false,
                                type_tag: Some(std::any::TypeId::of::<MarkFold>()),
                                ..Default::default()
                            },
                            |_, _, _, _, _| gpui::Empty,
                            |_, _, _, _| gpui::Empty,
                        )
                    })
                    .collect::<Vec<_>>();
                editor.fold_creases(creases, false, window, cx);
            });
        }

        /// Tab or Shift-Tab on a bullet, box or numbered line indents or
        /// outdents it, typed text or not. Returns whether it did.
        fn indent_list(
            &mut self,
            outdent: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> bool {
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let snapshot = editor.display_snapshot(cx);
                let selection = editor
                    .selections
                    .newest::<MultiBufferOffset>(&snapshot)
                    .range();
                let selection = selection.start.0..selection.end.0;
                let Some(edits) = super::list_indent_edits(&text, selection.clone(), outdent)
                else {
                    return false;
                };
                let start = super::shifted(selection.start, &edits);
                let end = super::shifted(selection.end, &edits);
                editor.transact(window, cx, |editor, window, cx| {
                    editor.edit(
                        edits.into_iter().rev().map(|(range, replacement)| {
                            (
                                MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                                replacement,
                            )
                        }),
                        cx,
                    );
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([MultiBufferOffset(start)..MultiBufferOffset(end)])
                    });
                });
                true
            })
        }

        /// ⌘B, ⌘I, ⌘U or ⌘S: bolds, italicises, underlines or strikes
        /// through the selection, or takes it off.
        fn toggle_mark(&mut self, mark: super::Mark, window: &mut Window, cx: &mut Context<Self>) {
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let snapshot = editor.display_snapshot(cx);
                let selection = editor
                    .selections
                    .newest::<MultiBufferOffset>(&snapshot)
                    .range();
                let (edits, selection) =
                    super::toggle_mark(&text, selection.start.0..selection.end.0, mark);
                editor.transact(window, cx, |editor, window, cx| {
                    if !edits.is_empty() {
                        editor.edit(
                            edits.into_iter().rev().map(|(range, replacement)| {
                                (
                                    MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                                    replacement,
                                )
                            }),
                            cx,
                        );
                    }
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections
                            .select_ranges([MultiBufferOffset(selection.start)
                                ..MultiBufferOffset(selection.end)])
                    });
                });
            });
            self.fold_marks(window, cx);
        }

        /// Folds each link in the text into a chip naming what it points to.
        fn fold_links(&mut self, pasted: bool, window: &mut Window, cx: &mut Context<Self>) {
            let chips = &mut self.chips;
            let mut wanted = Vec::new();
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let buffer = editor.buffer().read(cx).snapshot(cx);
                chips.retain(|range| {
                    range.start.to_offset(&buffer).0 < range.end.to_offset(&buffer).0
                });
                let folded: Vec<Range<usize>> = chips
                    .iter()
                    .map(|range| range.start.to_offset(&buffer).0..range.end.to_offset(&buffer).0)
                    .collect();
                let mut creases = Vec::new();
                for sticky_links::Link {
                    range,
                    url: link,
                    name,
                } in sticky_links::find(&text)
                {
                    if folded.contains(&range) {
                        continue;
                    }
                    let finished = text[range.end..].starts_with(char::is_whitespace);
                    if !finished && !pasted {
                        continue;
                    }
                    let anchors = buffer.anchor_after(MultiBufferOffset(range.start))
                        ..buffer.anchor_before(MultiBufferOffset(range.end));
                    chips.push(anchors.clone());
                    if sticky_links::needs_title(&link) {
                        wanted.push(link.clone());
                    }
                    creases.push(Crease::inline(
                        anchors,
                        chip_placeholder(link, name, self.id),
                        |_, _, _, _, _| gpui::Empty,
                        |_, _, _, _| gpui::Empty,
                    ));
                }
                editor.fold_creases(creases, false, window, cx);
            });
            for link in wanted {
                let editor = self.editor.downgrade();
                cx.spawn(async move |_, cx| {
                    let fetched = cx
                        .background_spawn(async move { sticky_links::fetch_title(&link) })
                        .await;
                    if fetched.is_some() {
                        editor.update(cx, |_, cx| cx.notify()).log_err();
                    }
                })
                .detach();
            }
        }

        /// Where each box sits in the editor, with whether it is ticked: the
        /// middle of its character, and the line height around it.
        fn box_positions(
            &self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Vec<(usize, bool, Point<Pixels>)> {
            let text = self.editor.read(cx).text(cx);
            let boxes = super::checkboxes(&text);
            if boxes.is_empty() {
                return Vec::new();
            }
            self.editor.update(cx, |editor, cx| {
                let snapshot = editor.snapshot(window, cx);
                let buffer = editor.buffer().read(cx).snapshot(cx);
                let line_height = editor
                    .style(cx)
                    .text
                    .line_height_in_pixels(window.rem_size());
                let glyph = "☐".len();
                boxes
                    .into_iter()
                    .filter_map(|(offset, checked)| {
                        let start = buffer.anchor_before(MultiBufferOffset(offset));
                        let end = buffer.anchor_before(MultiBufferOffset(offset + glyph));
                        let start = editor.to_pixel_point(start, &snapshot, window, cx)?;
                        let end = editor.to_pixel_point(end, &snapshot, window, cx)?;
                        let middle = point((start.x + end.x) / 2., start.y + line_height / 2.);
                        Some((offset, checked, middle))
                    })
                    .collect()
            })
        }

        /// The checkbox rows with the band each fills, top to bottom.
        fn box_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<BoxRow> {
            let text = self.editor.read(cx).text(cx);
            let boxes = super::checkboxes(&text);
            if boxes.is_empty() {
                return Vec::new();
            }
            self.editor.update(cx, |editor, cx| {
                let snapshot = editor.snapshot(window, cx);
                let buffer = editor.buffer().read(cx).snapshot(cx);
                let line_height = editor
                    .style(cx)
                    .text
                    .line_height_in_pixels(window.rem_size());
                let glyph = "☐".len();
                boxes
                    .into_iter()
                    .filter_map(|(offset, _)| {
                        let line_end =
                            offset + text[offset..].find('\n').unwrap_or(text.len() - offset);
                        let start = editor.to_pixel_point(
                            buffer.anchor_before(MultiBufferOffset(offset)),
                            &snapshot,
                            window,
                            cx,
                        )?;
                        let after_box = editor.to_pixel_point(
                            buffer.anchor_before(MultiBufferOffset(offset + glyph)),
                            &snapshot,
                            window,
                            cx,
                        )?;
                        let end = editor.to_pixel_point(
                            buffer.anchor_before(MultiBufferOffset(line_end)),
                            &snapshot,
                            window,
                            cx,
                        )?;
                        Some(BoxRow {
                            line: text[..offset].matches('\n').count(),
                            top: start.y,
                            bottom: end.y + line_height,
                            middle: point((start.x + after_box.x) / 2., start.y + line_height / 2.),
                        })
                    })
                    .collect()
            })
        }

        fn row_press(&mut self, row: BoxRow, event: &MouseDownEvent, cx: &mut Context<Self>) {
            cx.stop_propagation();
            let text = self.editor.read(cx).text(cx);
            let words = text
                .split('\n')
                .nth(row.line)
                .map(|line| {
                    let line = line.trim_start();
                    line.strip_prefix(super::BOX).unwrap_or(line).to_owned()
                })
                .unwrap_or_default();
            let pointer = event.position.y - self.text_origin.get().y;
            self.row_drag = Some(RowDrag {
                line: row.line,
                words: words.into(),
                grab: pointer - row.top,
                pointer,
                height: row.bottom - row.top,
                slot: None,
                slot_from: row.top,
            });
            cx.notify();
        }

        fn row_drag_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
            let origin = self.text_origin.get();
            if let Some(drag) = &mut self.row_drag {
                drag.pointer = position.y - origin.y;
                cx.notify();
            }
        }

        /// Where a dragged row would land: the slot among the other rows,
        /// the line it goes to, and the y of the drop line.
        fn drop_target(drag: &RowDrag, rows: &[BoxRow]) -> Option<(usize, usize, Pixels)> {
            let others: Vec<&BoxRow> = rows.iter().filter(|row| row.line != drag.line).collect();
            let first = others.first()?;
            let ghost_middle = drag.pointer - drag.grab + drag.height / 2.;
            let slot = others
                .iter()
                .filter(|row| (row.top + row.bottom) / 2. < ghost_middle)
                .count();
            let after_removal = |line: usize| if line > drag.line { line - 1 } else { line };
            Some(if slot == 0 {
                (0, after_removal(first.line), first.top)
            } else {
                let above = others[slot - 1];
                (slot, after_removal(above.line) + 1, above.bottom)
            })
        }

        fn row_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let Some(drag) = self.row_drag.take() else {
                return;
            };
            cx.notify();
            let rows = self.box_rows(window, cx);
            let Some((_, to, _)) = Self::drop_target(&drag, &rows) else {
                return;
            };
            self.editor.update(cx, |editor, cx| {
                let text = editor.text(cx);
                let moved = super::move_line(&text, drag.line, to);
                if moved == text {
                    return;
                }
                let (range, replacement) = super::minimal_edit(&text, &moved);
                editor.edit(
                    [(
                        MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                        replacement,
                    )],
                    cx,
                );
            });
        }

        fn grip_press(&mut self, event: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
            self.grip_pressed_at = Some(event.position);
        }

        fn grip_drag(
            &mut self,
            event: &MouseMoveEvent,
            window: &mut Window,
            _: &mut Context<Self>,
        ) {
            let Some(pressed_at) = self.grip_pressed_at else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let moved = event.position - pressed_at;
            if moved.x.abs() > px(DRAG_DISTANCE) || moved.y.abs() > px(DRAG_DISTANCE) {
                self.grip_pressed_at = None;
                window.start_window_move();
            }
        }

        fn resize_press(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
            let Some(ns_window) = ns_window_of(window) else {
                return;
            };
            // SAFETY: the window is live.
            let frame: NSRect = unsafe { msg_send![ns_window, frame] };
            self.resize = Some(Resize {
                edge,
                mouse: mouse_location(),
                frame,
            });
            cx.stop_propagation();
            cx.notify();
        }

        /// gpui has no native resize for a borderless note, so it is resized
        /// here. The frame is set whole so the top edge stays put (AppKit
        /// would otherwise grow the note upward), and the mouse is read
        /// globally so a fast drag past the handle keeps resizing.
        fn resize_drag(&mut self, pressed: bool, window: &mut Window, cx: &mut Context<Self>) {
            let Some(resize) = self.resize else {
                return;
            };
            if !pressed {
                self.resize = None;
                set_native_cursor(None);
                cx.notify();
                return;
            }
            // Hold the resize cursor for the whole drag, even off the handle.
            set_native_cursor(Some(resize.edge.cursor()));
            let frame = resized_frame(resize, mouse_location());
            let Some(ns_window) = ns_window_of(window) else {
                return;
            };
            // Set from a foreground task, not inside this event: AppKit
            // reports the new size straight away, and gpui can only take
            // it once nothing else holds the app.
            cx.foreground_executor()
                .spawn(async move {
                    // SAFETY: the window outlives a drag on it.
                    unsafe {
                        let current: NSRect = msg_send![ns_window, frame];
                        if (current.origin.x - frame.origin.x).abs() > 0.5
                            || (current.origin.y - frame.origin.y).abs() > 0.5
                            || (current.size.width - frame.size.width).abs() > 0.5
                            || (current.size.height - frame.size.height).abs() > 0.5
                        {
                            let _: () = msg_send![ns_window, setFrame: frame display: YES];
                        }
                    }
                })
                .detach();
        }

        /// An invisible strip along one side or corner that resizes the note.
        fn resize_handle(&self, edge: Edge, cx: &mut Context<Self>) -> Stateful<Div> {
            let name = match edge {
                Edge::Left => "left",
                Edge::Right => "right",
                Edge::Bottom => "bottom",
                Edge::TopLeft => "top-left",
                Edge::TopRight => "top-right",
                Edge::BottomLeft => "bottom-left",
                Edge::BottomRight => "bottom-right",
            };
            let edge_width = px(RESIZE_EDGE);
            let corner = px(RESIZE_HANDLE);
            let handle_group = SharedString::from(format!("brainz-sticky-{name}-{}", self.id));
            let note_group = SharedString::from(format!("brainz-sticky-{}", self.id));
            let cue = ink(self.id, cx).opacity(0.45);
            let handle = div()
                .id(SharedString::from(format!(
                    "brainz-sticky-resize-{name}-{}",
                    self.id
                )))
                .group(handle_group.clone())
                .absolute()
                .cursor(edge.cursor())
                .on_hover(cx.listener(move |this, hovered: &bool, _, _| {
                    if this.resize.is_none() {
                        set_native_cursor(hovered.then(|| edge.cursor()));
                    }
                }))
                .on_mouse_move(move |_, _, _| set_native_cursor(Some(edge.cursor())))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.resize_press(edge, window, cx)),
                );
            // A bracket that hugs the rounded corner, shown while the mouse
            // is on that corner, so it reads as something to pull.
            let bracket = |this: Stateful<Div>| {
                let mark = div()
                    .absolute()
                    .size(px(12.))
                    .border_color(cue)
                    .visible_on_hover(handle_group.clone());
                let mark = match edge {
                    Edge::TopLeft => mark
                        .top(px(3.))
                        .left(px(3.))
                        .border_t_2()
                        .border_l_2()
                        .rounded_tl(px(7.)),
                    Edge::TopRight => mark
                        .top(px(3.))
                        .right(px(3.))
                        .border_t_2()
                        .border_r_2()
                        .rounded_tr(px(7.)),
                    Edge::BottomLeft => mark
                        .bottom(px(3.))
                        .left(px(3.))
                        .border_b_2()
                        .border_l_2()
                        .rounded_bl(px(7.)),
                    Edge::BottomRight => mark
                        .bottom(px(3.))
                        .right(px(3.))
                        .border_b_2()
                        .border_r_2()
                        .rounded_br(px(7.)),
                    Edge::Left | Edge::Right | Edge::Bottom => return this,
                };
                this.child(mark)
            };
            // Along a side: a short bar in its middle.
            let bar = |this: Stateful<Div>| {
                let mark = div()
                    .absolute()
                    .rounded_full()
                    .bg(cue)
                    .visible_on_hover(handle_group.clone());
                let mark = match edge {
                    Edge::Left => mark
                        .left(px(2.))
                        .top(relative(0.5))
                        .mt(px(-10.))
                        .w(px(2.))
                        .h(px(20.)),
                    Edge::Right => mark
                        .right(px(2.))
                        .top(relative(0.5))
                        .mt(px(-10.))
                        .w(px(2.))
                        .h(px(20.)),
                    Edge::Bottom => mark
                        .bottom(px(2.))
                        .left(relative(0.5))
                        .ml(px(-10.))
                        .h(px(2.))
                        .w(px(20.)),
                    _ => return this,
                };
                this.child(mark)
            };
            let handle = bar(bracket(handle));
            match edge {
                Edge::Left => handle
                    .left_0()
                    .top(px(GRIP_HEIGHT))
                    .bottom(corner)
                    .w(edge_width),
                Edge::Right => handle
                    .right_0()
                    .top(px(GRIP_HEIGHT))
                    .bottom(corner)
                    .w(edge_width),
                Edge::Bottom => handle.bottom_0().left(corner).right(corner).h(edge_width),
                Edge::BottomLeft => handle.bottom_0().left_0().size(corner),
                // Smaller at the top, where the strip above them drags.
                Edge::TopLeft => handle.top_0().left_0().size(px(TOP_CORNER)),
                Edge::TopRight => handle.top_0().right_0().size(px(TOP_CORNER)),
                // The main grab spot: big, and marked with a little grip
                // that only shows while the mouse is over the note, and
                // gives way to the bracket on the corner itself.
                Edge::BottomRight => handle
                    .bottom_0()
                    .right_0()
                    .size(corner)
                    .flex()
                    .items_end()
                    .justify_end()
                    .p(px(4.))
                    .child(
                        div()
                            .invisible()
                            .group_hover(note_group, |this| this.visible())
                            .group_hover(handle_group, |this| this.invisible())
                            .child(
                                svg()
                                    .path(IconName::ArrowDownRight.path())
                                    .size(px(10.))
                                    .text_color(ink(self.id, cx).opacity(0.35)),
                            ),
                    ),
            }
        }
    }

    impl crate::marked_text::MarkedEditor for StickyView {
        fn editable(&self) -> Option<&Entity<Editor>> {
            Some(&self.editor)
        }

        fn transform(
            text: &str,
            selection: std::ops::Range<usize>,
            key: super::MarkEdit,
        ) -> Option<(String, usize)> {
            super::edit_styled_text(text, selection, key)
        }
    }

    impl Render for StickyView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let boxes = self.box_positions(window, cx);
            let rows = self.box_rows(window, cx);
            // Its own color, or the avatar's when it has none.
            let color: Hsla = rgb(super::swatch_by_id(self.id, cx)).into();
            let dark = color.l < 0.3;
            let mut edge = color;
            edge.l = if dark { color.l + 0.12 } else { color.l * 0.82 };
            let ink: Hsla = rgb(if dark { LIGHT_INK } else { INK }).into();

            let ui_settings = theme_settings::ThemeSettings::get_global(cx);
            // Use distinct CoreText faces for regular and bold. The bundled
            // variable UI font can resolve both weights to the same face.
            let font_family = SharedString::from("Helvetica Neue");
            let font_size = ui_settings.ui_font_size(cx);
            self.editor.update(cx, |editor, cx| {
                // A whole-line selection includes its newline. Keep that range
                // for copy/delete, but show the caret only at insertion points.
                let selection = editor
                    .selections
                    .newest::<MultiBufferOffset>(&editor.display_snapshot(cx));
                let caret = if selection.is_empty() {
                    ink
                } else {
                    ink.opacity(0.)
                };
                if editor.cursor_color() != Some(caret) {
                    editor.set_cursor_color(Some(caret), cx);
                }
                // The theme's selection tint vanishes on a colored note; the
                // note's own ink shows on every swatch.
                let selection = ink.opacity(if dark { 0.3 } else { 0.22 });
                if editor.selection_color() != Some(selection) {
                    editor.set_selection_color(Some(selection), cx);
                }
                editor.set_text_style_refinement(TextStyleRefinement {
                    font_family: Some(font_family.clone()),
                    font_size: Some(font_size.into()),
                    color: Some(ink),
                    ..Default::default()
                });
            });

            let grip = div()
                .id(("brainz-sticky-grip", self.id))
                .w_full()
                .h(px(GRIP_HEIGHT))
                .flex_none()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::grip_press))
                .on_mouse_move(cx.listener(Self::grip_drag))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.grip_pressed_at = None),
                );

            let handles = [
                Edge::Left,
                Edge::Right,
                Edge::Bottom,
                Edge::TopLeft,
                Edge::TopRight,
                Edge::BottomLeft,
                Edge::BottomRight,
            ]
            .map(|edge| self.resize_handle(edge, cx));
            // While resizing, follow the mouse anywhere, not just over the
            // thin handle it was pressed on.
            let resizing = self.resize.map(|resize| resize.edge);
            let entity = cx.entity().downgrade();
            let follow = canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let on_move = entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            let pressed = event.pressed_button == Some(MouseButton::Left);
                            on_move
                                .update(cx, |this, cx| {
                                    this.resize_drag(pressed, window, cx);
                                    if pressed {
                                        this.row_drag_move(event.position, cx);
                                    } else if this.row_drag.is_some() {
                                        this.row_drop(window, cx);
                                    }
                                })
                                .ok();
                        }
                    });
                    let on_up = entity;
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            on_up
                                .update(cx, |this, cx| {
                                    this.resize_drag(false, window, cx);
                                    this.row_drop(window, cx);
                                })
                                .ok();
                        }
                    });
                },
            )
            .absolute()
            .size_full();

            // Proper checkboxes drawn over the box characters: rounded, a
            // soft fill on hover, and a little pop when ticked.
            let box_size = (f32::from(font_size) * 0.95).round();
            let checkboxes = boxes.into_iter().map(|(offset, checked, middle)| {
                let left = f32::from(middle.x) - box_size / 2.;
                let top = f32::from(middle.y) - box_size / 2.;
                let id = SharedString::from(format!("brainz-sticky-box-{offset}-{checked}"));
                let pop = div()
                    .id(id.clone())
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .size(px(box_size))
                    .rounded(px(box_size * 0.32))
                    .border_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .map(|this| {
                        if checked {
                            this.border_color(ink).bg(ink).child(
                                Icon::new(IconName::Check)
                                    .size(IconSize::XSmall)
                                    .color(Color::Custom(color)),
                            )
                        } else {
                            this.border_color(ink.opacity(0.55))
                                .hover(|this| this.border_color(ink).bg(ink.opacity(0.14)))
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_box(offset, cx);
                        }),
                    );
                if checked {
                    pop.with_animation(
                        id,
                        Animation::new(Duration::from_millis(260)),
                        move |this, delta| {
                            // Overshoots a little, then settles.
                            let grow = 1. + (delta * std::f32::consts::PI).sin() * 0.22;
                            let size = box_size * grow;
                            this.size(px(size))
                                .left(px(left - (size - box_size) / 2.))
                                .top(px(top - (size - box_size) / 2.))
                        },
                    )
                    .into_any_element()
                } else {
                    pop.into_any_element()
                }
            });
            let completed = (!self.completed.is_empty()).then(|| {
                let open = self.completed_open;
                let rows = self.completed.iter().enumerate().map(|(index, words)| {
                    let row_group = SharedString::from(format!("brainz-done-{}-{index}", self.id));
                    h_flex()
                        .group(row_group.clone())
                        .w_full()
                        .gap_2()
                        .py(px(2.))
                        .items_center()
                        .child(
                            div()
                                .id(("brainz-done-box", index))
                                .flex_none()
                                .size(px(box_size))
                                .rounded(px(box_size * 0.32))
                                .border_2()
                                .border_color(ink.opacity(0.45))
                                .bg(ink.opacity(0.45))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|this| this.bg(ink.opacity(0.1)))
                                .tooltip(ui::Tooltip::text("Untick"))
                                .on_click(cx.listener(move |this, _, _, cx| this.untick(index, cx)))
                                .child(
                                    Icon::new(IconName::Check)
                                        .size(IconSize::XSmall)
                                        .color(Color::Custom(color)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(font_family.clone())
                                .text_size(font_size)
                                .text_color(ink.opacity(0.5))
                                .line_through()
                                .child(super::strip_marks(words)),
                        )
                        .child(
                            div()
                                .id(("brainz-done-forget", index))
                                .flex_none()
                                .size(px(18.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .visible_on_hover(row_group)
                                .hover(|this| this.bg(ink.opacity(0.12)))
                                .tooltip(ui::Tooltip::text("Delete"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.forget_completed(index, cx)
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(IconSize::XSmall)
                                        .color(Color::Custom(ink.opacity(0.6))),
                                ),
                        )
                });
                v_flex()
                    .w_full()
                    .mt_3()
                    .pt_2()
                    .border_t_1()
                    .border_color(ink.opacity(0.15))
                    .child(
                        h_flex()
                            .id(("brainz-sticky-completed", self.id))
                            .gap_1()
                            .py_1()
                            .items_center()
                            .cursor_pointer()
                            .text_color(ink.opacity(0.6))
                            .hover(|this| this.text_color(ink))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.completed_open = !this.completed_open;
                                cx.notify();
                            }))
                            .child(
                                Icon::new(if open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(IconSize::XSmall)
                                .color(Color::Custom(ink.opacity(0.6))),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.8))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!("Completed · {}", self.completed.len())),
                            ),
                    )
                    .when(open, |this| this.children(rows))
            });
            let dragging = self.row_drag.is_some();
            let sticky_id = self.id;
            // Six dots beside each box: grab them to drag the row.
            let grips = rows
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let row = *row;
                    let dot = || div().size(px(2.5)).rounded_full().bg(ink);
                    div()
                        .id(("brainz-sticky-row-grip", index))
                        .absolute()
                        .left(row.middle.x - px(box_size / 2. + 15.))
                        .top(row.middle.y - px(8.))
                        .w(px(11.))
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor(CursorStyle::OpenHand)
                        .opacity(0.35)
                        .hover(|this| this.opacity(0.85).bg(ink.opacity(0.08)))
                        .when(!dragging, |this| {
                            this.visible_on_hover(group_name(sticky_id))
                        })
                        .when(dragging, |this| this.invisible())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.row_press(row, event, cx)
                            }),
                        )
                        .child(
                            h_flex()
                                .gap(px(2.))
                                .child(v_flex().gap(px(2.)).child(dot()).child(dot()).child(dot()))
                                .child(v_flex().gap(px(2.)).child(dot()).child(dot()).child(dot())),
                        )
                })
                .collect::<Vec<_>>();
            let mut drag_layers: Vec<AnyElement> = Vec::new();
            if let Some(drag) = &self.row_drag {
                let target = Self::drop_target(drag, &rows);
                if let Some(from) = rows.iter().find(|row| row.line == drag.line) {
                    // The row's own place fades while it is lifted.
                    drag_layers.push(
                        div()
                            .absolute()
                            .left(px(-4.))
                            .right_0()
                            .top(from.top)
                            .h(from.bottom - from.top)
                            .rounded_md()
                            .bg(color.opacity(0.75))
                            .into_any_element(),
                    );
                }
                if let Some((slot, _, y)) = target {
                    let (glide_from, slot_id) = match drag.slot {
                        Some((previous, previous_y)) if previous != slot => (previous_y, slot),
                        Some((_, _)) => (drag.slot_from, slot),
                        None => (y, slot),
                    };
                    drag_layers.push(
                        h_flex()
                            .absolute()
                            .left(px(-6.))
                            .right_0()
                            .top(y - px(1.5))
                            .h(px(3.))
                            .items_center()
                            .child(div().flex_none().size(px(7.)).rounded_full().bg(ink))
                            .child(div().flex_1().h(px(2.)).rounded_full().bg(ink))
                            .with_animation(
                                ("brainz-sticky-drop", slot_id),
                                Animation::new(DROP_GLIDE).with_easing(gpui::ease_out_quint()),
                                move |line, delta| {
                                    line.top(glide_from + (y - glide_from) * delta - px(1.5))
                                },
                            )
                            .into_any_element(),
                    );
                }
                // The lifted row follows the pointer, raised off the paper.
                let lifted: Hsla = color.blend(gpui::white().opacity(0.18));
                drag_layers.push(
                    h_flex()
                        .absolute()
                        .left(px(-6.))
                        .right(px(-4.))
                        .top(drag.pointer - drag.grab)
                        .min_h(drag.height)
                        .px(px(6.))
                        .gap(px(f32::from(font_size) * 0.45))
                        .items_center()
                        .rounded_md()
                        .bg(lifted)
                        .border_1()
                        .border_color(edge)
                        .shadow_lg()
                        .cursor(CursorStyle::ClosedHand)
                        .child(
                            div()
                                .flex_none()
                                .size(px(box_size))
                                .rounded(px(box_size * 0.32))
                                .border_2()
                                .border_color(ink.opacity(0.55)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(font_family.clone())
                                .text_size(font_size)
                                .text_color(ink)
                                .child(drag.words.clone()),
                        )
                        .into_any_element(),
                );
            }
            // Remember the slot drawn, so the next move glides from it.
            if let Some(drag) = &mut self.row_drag {
                if let Some((slot, _, y)) = Self::drop_target(drag, &rows) {
                    match drag.slot {
                        Some((previous, previous_y)) if previous != slot => {
                            drag.slot_from = previous_y;
                            drag.slot = Some((slot, y));
                        }
                        Some(_) => drag.slot = Some((slot, y)),
                        None => {
                            drag.slot_from = y;
                            drag.slot = Some((slot, y));
                        }
                    }
                }
            }
            let text_origin = self.text_origin.clone();
            let track_origin = canvas(
                move |bounds, _, _| text_origin.set(bounds.origin),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full();
            let group = SharedString::from(format!("brainz-sticky-{}", self.id));
            crate::marked_text::capture(v_flex(), cx)
                .when(dragging, |this| this.cursor(CursorStyle::ClosedHand))
                .group(group.clone())
                .key_context("BrainzSticky")
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let keystroke = &event.keystroke;
                    let modifiers = keystroke.modifiers;
                    let command_only = modifiers.platform
                        && !modifiers.shift
                        && !modifiers.alt
                        && !modifiers.control;
                    match keystroke.key.as_str() {
                        "enter" => {
                            window.dispatch_action(Box::new(editor::actions::Newline), cx);
                            cx.stop_propagation();
                        }
                        "b" if command_only => {
                            this.toggle_mark(super::Mark::Bold, window, cx);
                            cx.stop_propagation();
                        }
                        "u" if command_only => {
                            this.toggle_mark(super::Mark::Underline, window, cx);
                            cx.stop_propagation();
                        }
                        "i" if command_only => {
                            this.toggle_mark(super::Mark::Italic, window, cx);
                            cx.stop_propagation();
                        }
                        "s" if command_only => {
                            this.toggle_mark(super::Mark::Strike, window, cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }))
                // ⌘U and ⌘I are bound to editor actions, which win over the
                // key handler above, so they are caught as those actions.
                .capture_action(cx.listener(
                    |this, _: &editor::actions::UndoSelection, window, cx| {
                        this.toggle_mark(super::Mark::Underline, window, cx);
                        cx.stop_propagation();
                    },
                ))
                .capture_action(cx.listener(
                    |this, _: &editor::actions::ShowSignatureHelp, window, cx| {
                        this.toggle_mark(super::Mark::Italic, window, cx);
                        cx.stop_propagation();
                    },
                ))
                .capture_action(cx.listener(|this, _: &editor::actions::Tab, window, cx| {
                    if this.indent_list(false, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(
                    cx.listener(|this, _: &editor::actions::Backtab, window, cx| {
                        if this.indent_list(true, window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                )
                .size_full()
                .relative()
                .bg(color)
                .border_1()
                .border_color(edge)
                .rounded_md()
                .shadow_md()
                .child(grip)
                .child(
                    div()
                        .id(("brainz-sticky-body", self.id))
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .min_h_0()
                        // Room on the left for each row's drag grip, and a
                        // gap under the drag strip so selecting the first line
                        // doesn't start moving the note.
                        .pl(px(20.))
                        .pt(px(6.))
                        .pr_3()
                        .pb_3()
                        .overflow_y_scroll()
                        .child(
                            v_flex()
                                .min_h_full()
                                .child(
                                    div()
                                        .relative()
                                        .child(self.editor.clone())
                                        .children(checkboxes)
                                        .children(grips)
                                        .child(track_origin)
                                        .children(drag_layers),
                                )
                                .children(completed)
                                .child(
                                    // Empty space under the text still
                                    // means "type here".
                                    div()
                                        .id(("brainz-sticky-space", self.id))
                                        .flex_grow(1.)
                                        .min_h(px(18.))
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.focus_text(window, cx)
                                            }),
                                        ),
                                ),
                        ),
                )
                // The original first line stays editable and keeps all its
                // offsets for checkbox dragging, folding, undo and selection.
                .when(self.scroll.offset().y < px(-5.), |note| {
                    let title = self.last_text.lines().next().unwrap_or("").trim();
                    if title.is_empty() || title.starts_with(['☐', '☑', '•']) {
                        return note;
                    }
                    note.child(
                        div()
                            .id(("sticky-pinned-title", self.id))
                            .debug_selector(|| "sticky-pinned-title".into())
                            .absolute()
                            .top(px(1.))
                            .left(px(1.))
                            .right(px(1.))
                            .pl(px(20.))
                            .pr(px(TOP_CORNER + 28.))
                            .py_2()
                            .rounded_t_md()
                            .border_b_1()
                            .border_color(edge)
                            .bg(color)
                            .text_color(ink)
                            .text_size(font_size)
                            .font_family(font_family.clone())
                            .font_weight(gpui::FontWeight::BOLD)
                            .truncate()
                            .occlude()
                            .cursor_pointer()
                            .tooltip(ui::Tooltip::text("Back to top"))
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::grip_press))
                            .on_mouse_move(cx.listener(Self::grip_drag))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| this.grip_pressed_at = None),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scroll.set_offset(Point::default());
                                cx.notify();
                            }))
                            .child(super::strip_marks(title)),
                    )
                })
                .child(
                    // Only there while the pointer is over the note, and
                    // drawn in its ink, never as a dark button.
                    div()
                        .id(("brainz-sticky-hide", self.id))
                        .absolute()
                        .top(px(4.))
                        .right(px(TOP_CORNER + 2.))
                        .size(px(20.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .visible_on_hover(group)
                        .hover(|this| this.bg(ink.opacity(0.12)))
                        .tooltip(ui::Tooltip::text("Hide"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click({
                            let id = self.id;
                            move |_, _, cx| {
                                cx.stop_propagation();
                                super::set_shown(id, false, cx);
                            }
                        })
                        .child(
                            Icon::new(IconName::EyeOff)
                                .size(IconSize::XSmall)
                                .color(Color::Custom(ink.opacity(0.7))),
                        ),
                )
                .children(handles)
                .child(follow)
                .when_some(resizing, |this, edge| this.cursor(edge.cursor()))
        }
    }
}
