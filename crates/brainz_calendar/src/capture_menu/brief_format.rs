//! Formatting for result notes. The text stays Markdown, so a brief reads the
//! same wherever it is copied: `**bold**`, `_italic_`, `<u>underline</u>`,
//! `- ` bullets, `- [ ] ` checkboxes, `1. ` numbers and pipe tables.

use std::ops::Range;

// Darker versions of the tab colors keep text readable on white paper.
pub(super) const INKS: &[(u32, &str)] = &[
    (0x926200, r##"<span style="color:#926200">"##),
    (0xbc4736, r##"<span style="color:#bc4736">"##),
    (0x3c7335, r##"<span style="color:#3c7335">"##),
    (0x146c9c, r##"<span style="color:#146c9c">"##),
    (0x7344a0, r##"<span style="color:#7344a0">"##),
    (0xad3f74, r##"<span style="color:#ad3f74">"##),
    (0x526171, r##"<span style="color:#526171">"##),
    (0x08746c, r##"<span style="color:#08746c">"##),
    (0xa34b07, r##"<span style="color:#a34b07">"##),
    (0x4455ad, r##"<span style="color:#4455ad">"##),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mark {
    Bold,
    Italic,
    Underline,
    Color(Option<usize>),
}

impl Mark {
    fn open(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "_",
            Mark::Underline => "<u>",
            Mark::Color(index) => index.map_or("", |i| INKS[i].1),
        }
    }

    fn close(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "_",
            Mark::Underline => "</u>",
            Mark::Color(Some(_)) => "</span>",
            Mark::Color(None) => "",
        }
    }
}

pub(super) type Styled = crate::marked_text::Styled<Mark>;

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// Italic runs in one line, written `*words*` or `_words_`. A lone `*` that
/// is part of `**`, a `* ` bullet, or an underscore inside a word such as
/// `snake_case` is plain text.
fn italic_runs(line: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let bullet_at = {
        let indent = line.len() - line.trim_start().len();
        line[indent..].starts_with("* ").then_some(indent)
    };
    let mut runs = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let (at, delimiter) = chars[index];
        let previous = index.checked_sub(1).map(|i| chars[i].1);
        let next = chars.get(index + 1).map(|(_, c)| *c);
        let opens = match delimiter {
            '*' => {
                previous != Some('*')
                    && next.is_some_and(|c| c != '*' && !c.is_whitespace())
                    && bullet_at != Some(at)
            }
            '_' => {
                !previous.is_some_and(is_word)
                    && next.is_some_and(|c| c != '_' && !c.is_whitespace())
            }
            _ => false,
        };
        if !opens {
            index += 1;
            continue;
        }
        let closing = (index + 2..chars.len()).find(|&end| {
            let (_, c) = chars[end];
            let before = chars[end - 1].1;
            let after = chars.get(end + 1).map(|(_, c)| *c);
            c == delimiter
                && !before.is_whitespace()
                && before != delimiter
                && match delimiter {
                    '*' => after != Some('*'),
                    _ => !after.is_some_and(is_word),
                }
        });
        match closing {
            Some(end) => {
                let close_at = chars[end].0;
                runs.push((at..at + 1, close_at..close_at + 1));
                index = end + 1;
            }
            None => index += 1,
        }
    }
    runs
}

/// Every bold, italic and underlined run in `text`. A run never spans lines.
pub(super) fn styled_runs(text: &str) -> Vec<Styled> {
    let mut runs = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        for (mark, opening, closing) in [Mark::Bold, Mark::Underline]
            .into_iter()
            .chain((0..INKS.len()).map(|i| Mark::Color(Some(i))))
            .map(|mark| (mark, mark.open(), mark.close()))
            .chain([(Mark::Italic, "<i>", "</i>")])
        {
            let mut from = 0;
            while let Some(open) = line[from..].find(opening).map(|at| from + at) {
                let inner_start = open + opening.len();
                let Some(close) = line[inner_start..].find(closing).map(|at| inner_start + at)
                else {
                    break;
                };
                let close_end = close + closing.len();
                runs.push(Styled {
                    mark,
                    open: line_start + open..line_start + inner_start,
                    inner: line_start + inner_start..line_start + close,
                    close: line_start + close..line_start + close_end,
                });
                from = close_end;
            }
        }
        for (open, close) in italic_runs(line) {
            runs.push(Styled {
                mark: Mark::Italic,
                open: line_start + open.start..line_start + open.end,
                inner: line_start + open.end..line_start + close.start,
                close: line_start + close.start..line_start + close.end,
            });
        }
        line_start += line.len() + 1;
    }
    runs.sort_by_key(|run| run.open.start);
    runs
}

fn paint(
    text: &str,
    selection: Range<usize>,
    mark: Mark,
) -> (Vec<(Range<usize>, String)>, Range<usize>) {
    let runs = styled_runs(text);
    let mut edits = Vec::new();
    let mut offset = 0;
    let mut shift = 0isize;
    let mut first = None;
    let mut last = 0;
    for line in text.split('\n') {
        let prefix = list_prefix(line).map_or_else(|| heading(line).map_or(0, |h| h.0), |p| p.len);
        let start = selection.start.max(offset + prefix);
        let end = selection.end.min(offset + line.len());
        offset += line.len() + 1;
        if start >= end {
            continue;
        }
        let mut range = start..end;
        let mut before = String::new();
        let mut after = String::new();
        let mut middle = text[start..end].to_owned();
        for run in runs.iter().filter(|r| {
            matches!(r.mark, Mark::Color(_)) && r.open.start < end && r.close.end > start
        }) {
            range.start = range.start.min(run.open.start);
            range.end = range.end.max(run.close.end);
            if run.inner.start < start {
                before = format!(
                    "{}{}",
                    &text[run.open.start..start.min(run.inner.end)],
                    run.mark.close()
                );
            }
            if end < run.inner.end {
                after = format!(
                    "{}{}",
                    run.mark.open(),
                    &text[run.inner.start.max(end)..run.close.end]
                );
            }
            middle = middle
                .replace(run.mark.open(), "")
                .replace(run.mark.close(), "");
        }
        if middle.trim().is_empty() {
            continue;
        }
        let replacement = format!("{before}{}{middle}{}{after}", mark.open(), mark.close());
        let inner = range.start.saturating_add_signed(shift) + before.len() + mark.open().len();
        first.get_or_insert(inner);
        last = inner + middle.len();
        shift += replacement.len() as isize - range.len() as isize;
        edits.push((range, replacement));
    }
    (edits, first.map_or(selection, |start| start..last))
}

/// What ⌘B, ⌘I or ⌘U does to `text` with `selection`: the edits, in order,
/// as `(range, replacement)`, and where the selection ends up.
///
/// Inside a run of that style it is taken off. A selection is wrapped one run
/// per line, leaving out list markers and surrounding spaces. A bare caret
/// wraps the word it is in, or between words starts an empty run.
pub(super) fn toggle_mark(
    text: &str,
    selection: Range<usize>,
    mark: Mark,
) -> (Vec<(Range<usize>, String)>, Range<usize>) {
    if matches!(mark, Mark::Color(_)) {
        return paint(text, selection, mark);
    }
    if let Some(run) = styled_runs(text).into_iter().find(|run| {
        run.mark == mark && run.inner.start <= selection.start && selection.end <= run.inner.end
    }) {
        if selection.is_empty() && selection.start == run.inner.end && !run.inner.is_empty() {
            return (Vec::new(), run.close.end..run.close.end);
        }
        let shift = run.open.len();
        return (
            vec![(run.open, String::new()), (run.close, String::new())],
            selection.start - shift..selection.end - shift,
        );
    }
    let (open, close) = (mark.open(), mark.close());
    if selection.is_empty() {
        let at = selection.start;
        let word = |c: char| c.is_alphanumeric() || c == '\'';
        let start = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| word(*c))
            .last()
            .map_or(at, |(index, _)| index);
        let end = text[at..]
            .char_indices()
            .find(|(_, c)| !word(*c))
            .map_or(text.len(), |(index, _)| at + index);
        let caret = at + open.len();
        if start == end {
            // Two adjacent underscores are not an italic run in Markdown.
            if mark == Mark::Italic {
                return (vec![(at..at, "<i></i>".into())], at + 3..at + 3);
            }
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
            let mut start = from;
            if from == line_start
                && let Some(prefix) = list_prefix(line)
            {
                start = line_start + prefix.len;
            }
            let part = &text[start.min(to)..to];
            let trimmed = part.trim_start();
            start = start.min(to) + part.len() - trimmed.len();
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum List {
    Bullet,
    Task,
    Numbered,
}

/// The list marker a line starts with, after its indent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Prefix {
    pub kind: List,
    /// Bytes of indent before the marker.
    pub indent: usize,
    /// Bytes from the start of the line to the end of the marker.
    pub len: usize,
    pub checked: bool,
    pub number: u64,
}

pub(super) fn list_prefix(line: &str) -> Option<Prefix> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent..];
    let bullet = ["- ", "* ", "+ ", "• "]
        .into_iter()
        .find(|mark| rest.starts_with(mark))
        .unwrap_or("");
    let body = &rest[bullet.len()..];
    for marker in ["[]", "[ ]", "[x]", "[X]"] {
        if let Some(after) = body.strip_prefix(marker)
            && (after.is_empty() || after.starts_with(' '))
        {
            return Some(Prefix {
                kind: List::Task,
                indent,
                len: indent + bullet.len() + marker.len() + usize::from(after.starts_with(' ')),
                checked: marker.eq_ignore_ascii_case("[x]"),
                number: 0,
            });
        }
    }
    if !bullet.is_empty() {
        return Some(Prefix {
            kind: List::Bullet,
            indent,
            len: indent + bullet.len(),
            checked: false,
            number: 0,
        });
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && (rest[digits..].starts_with(". ") || rest[digits..].starts_with(") "))
    {
        return Some(Prefix {
            kind: List::Numbered,
            indent,
            len: indent + digits + 2,
            checked: false,
            number: rest[..digits].parse().ok()?,
        });
    }
    None
}

/// The marker a new item after `prefix` on `line` starts with.
fn next_marker(line: &str, prefix: Prefix) -> String {
    match prefix.kind {
        List::Bullet => line[..prefix.len].to_owned(),
        List::Task => {
            let leader = line[..prefix.len]
                .split_once('[')
                .map_or("", |(leader, _)| leader);
            format!("{leader}[ ] ")
        }
        List::Numbered => format!("{}{}. ", &line[..prefix.indent], prefix.number + 1),
    }
}

pub(super) fn edit_styled_text(
    text: &str,
    selection: Range<usize>,
    key: crate::marked_text::MarkEdit,
) -> Option<(String, usize)> {
    use crate::marked_text::MarkEdit;

    let runs = styled_runs(text);
    // A folded checkbox or heading is one unit even beside nested styles.
    if selection.is_empty() && key == MarkEdit::Backspace {
        let mut at = selection.start;
        for run in runs.iter().rev() {
            if run.open.end == at {
                at = run.open.start;
            }
        }
        let before = text.get(..at)?.rsplit('\n').next()?;
        let prefix = list_prefix(before)
            .map(|prefix| prefix.len)
            .or_else(|| heading(before).map(|(len, _)| len));
        if prefix == Some(before.len()) {
            let start = at - before.len();
            let mut result = text.to_owned();
            result.replace_range(start..at, "");
            return Some((result, start));
        }
    }
    crate::marked_text::edit(text, selection, key, &runs, |previous| {
        let prefix = list_prefix(previous)?;
        (!previous[prefix.len..].trim().is_empty()).then(|| next_marker(previous, prefix))
    })
}

/// Edits after Enter is pressed at the end of `old`'s list item, turning it
/// into `new`: the next item gets the same kind of marker, and Enter on an
/// empty item ends the list instead.
pub(super) fn continue_list(
    old: &str,
    new: &str,
    cursor: Option<usize>,
) -> Vec<(Range<usize>, String)> {
    if let Some(at) = cursor
        && let Some(before) = new.get(..at)
        && before.ends_with(']')
        && new
            .get(at..)
            .is_some_and(|after| after.is_empty() || after.starts_with('\n'))
        && old.len() < new.len()
    {
        let line = before.rsplit('\n').next().unwrap_or_default();
        if let Some(prefix) = list_prefix(line)
            && prefix.kind == List::Task
            && prefix.len == line.len()
        {
            let marker = if prefix.checked { "- [x] " } else { "- [ ] " };
            return vec![(at - line.len() + prefix.indent..at, marker.to_owned())];
        }
    }
    let Some(newline) = crate::sticky::inserted_newline(old, new, cursor) else {
        return Vec::new();
    };
    let previous_start = new[..newline].rfind('\n').map_or(0, |index| index + 1);
    let previous = &new[previous_start..newline];
    let Some(prefix) = list_prefix(previous) else {
        return Vec::new();
    };
    if previous[prefix.len..].trim().is_empty() {
        return vec![(previous_start..newline + 1, String::new())];
    }
    vec![(newline + 1..newline + 1, next_marker(previous, prefix))]
}

/// ⌘⇧8, ⌘⇧L or ⌘⇧7: makes the selected lines bullets, checkboxes or a
/// numbered list, or plain again when they already all are.
pub(super) fn toggle_list(
    text: &str,
    selection: Range<usize>,
    kind: List,
) -> Vec<(Range<usize>, String)> {
    let lines = selected_lines(text, selection);
    let all = !lines.is_empty()
        && lines
            .iter()
            .all(|(_, line)| list_prefix(line).is_some_and(|prefix| prefix.kind == kind));
    list_edits(lines, all, kind)
}

fn selected_lines(text: &str, selection: Range<usize>) -> Vec<(usize, &str)> {
    let first = text[..selection.start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let mut lines = Vec::new();
    let mut line_start = first;
    for line in text[first..].split('\n') {
        let touched = line_start <= selection.end
            && (line_start < selection.end || selection.is_empty() || lines.is_empty());
        if !touched {
            break;
        }
        lines.push((line_start, line));
        line_start += line.len() + 1;
    }
    let several = lines.len() > 1;
    lines
        .into_iter()
        .filter(|(_, line)| !several || !line.trim().is_empty())
        .collect()
}

/// None leaves Tab to the editor. An empty edit list consumes Shift-Tab at the root.
pub(super) fn indent_list(
    text: &str,
    selection: Range<usize>,
    outdent: bool,
) -> Option<Vec<(Range<usize>, String)>> {
    const STEP: &str = "    ";
    let mut edits = Vec::new();
    let mut found = false;
    for (start, line) in selected_lines(text, selection) {
        let Some(prefix) = list_prefix(line) else {
            continue;
        };
        found = true;
        let end = start + prefix.indent;
        if !outdent {
            edits.push((end..end, STEP.to_owned()));
        } else if prefix.indent > 0 {
            let spaces = line[..prefix.indent]
                .bytes()
                .rev()
                .take(STEP.len())
                .take_while(|byte| *byte == b' ')
                .count();
            edits.push((end - spaces.max(1)..end, String::new()));
        }
    }
    found.then_some(edits)
}

fn list_edits(lines: Vec<(usize, &str)>, all: bool, kind: List) -> Vec<(Range<usize>, String)> {
    let mut number = 0;
    lines
        .into_iter()
        .map(|(start, line)| {
            let existing = list_prefix(line);
            let indent = existing.map_or_else(
                || line.len() - line.trim_start_matches([' ', '\t']).len(),
                |prefix| prefix.indent,
            );
            let end = existing.map_or(indent, |prefix| prefix.len);
            let marker = if all {
                String::new()
            } else {
                number += 1;
                match kind {
                    List::Bullet => "- ".to_owned(),
                    List::Task => "- [ ] ".to_owned(),
                    List::Numbered => format!("{number}. "),
                }
            };
            (start + indent..start + end, marker)
        })
        .collect()
}

/// The edit that ticks or unticks the checkbox of the item on `line_start`.
pub(super) fn toggle_checkbox(text: &str, line_start: usize) -> Option<(Range<usize>, String)> {
    let line = text[line_start..].split('\n').next()?;
    let prefix = list_prefix(line).filter(|prefix| prefix.kind == List::Task)?;
    let marker = &line[..prefix.len];
    let mark = line_start + marker.find('[')? + 1;
    Some((
        mark..line_start + marker.find(']')?,
        if prefix.checked { " " } else { "x" }.to_owned(),
    ))
}

/// A Markdown heading: the `#` marker to hide and how deep it is.
pub(super) fn heading(line: &str) -> Option<(usize, usize)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    ((1..=6).contains(&hashes) && line[hashes..].starts_with(' ')).then_some((hashes + 1, hashes))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Align {
    Left,
    Center,
    Right,
}

/// A pipe table: the whole lines it covers, and its cells as plain text.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Table {
    /// From the start of the header line to the end of the last row.
    pub lines: Range<usize>,
    pub header: Vec<String>,
    pub align: Vec<Align>,
    pub rows: Vec<Vec<String>>,
}

/// Locate a single Markdown cell without rewriting adjacent formatting or alignment.
pub(super) fn cell_range(text: &str, row: usize, column: usize) -> Option<Range<usize>> {
    let mut offset = 0;
    let mut lines = text.split('\n');
    let has_divider = row > 0 && lines.clone().nth(1).and_then(delimiter_row).is_some();
    for _ in 0..row + usize::from(has_divider) {
        offset += lines.next()?.len() + 1;
    }
    let line = lines.next()?;
    let trimmed = line.trim_start();
    let body = trimmed.strip_prefix('|').unwrap_or(trimmed);
    offset += line.len() - body.len();
    let mut current = 0;
    let mut start = 0;
    let mut escaped = false;
    for (at, ch) in body.char_indices().chain([(body.len(), '|')]) {
        if ch == '|' && !escaped {
            if current == column {
                let raw = &body[start..at];
                let content = raw.trim();
                let leading = if content.is_empty() {
                    raw.char_indices()
                        .nth(raw.chars().count() / 2)
                        .map_or(0, |(at, _)| at)
                } else {
                    raw.len() - raw.trim_start().len()
                };
                let from = offset + start + leading;
                return Some(from..from + content.len());
            }
            start = at + 1;
            current += 1;
        }
        escaped = ch == '\\' && !escaped;
    }
    None
}

fn cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut escaped = false;
    for c in trimmed.chars() {
        match c {
            '\\' if !escaped => escaped = true,
            '|' if !escaped => cells.push(std::mem::take(&mut cell)),
            _ => {
                if escaped && c != '|' {
                    cell.push('\\');
                }
                escaped = false;
                cell.push(c);
            }
        }
    }
    cells.push(cell);
    cells.into_iter().map(|cell| plain(cell.trim())).collect()
}

/// `text` with its inline formatting markers and code ticks taken out.
pub(super) fn plain(text: &str) -> String {
    let mut cuts: Vec<Range<usize>> = styled_runs(text)
        .into_iter()
        .flat_map(|run| [run.open, run.close])
        .collect();
    cuts.extend(
        text.char_indices()
            .filter(|(_, c)| *c == '`')
            .map(|(at, _)| at..at + 1),
    );
    cuts.sort_by_key(|cut| cut.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for cut in cuts {
        if cut.start >= at {
            out.push_str(&text[at..cut.start]);
            at = cut.end;
        }
    }
    out.push_str(&text[at..]);
    out
}

fn delimiter_row(line: &str) -> Option<Vec<Align>> {
    if !line.contains('-') || !line.contains('|') && !line.trim_start().starts_with('-') {
        return None;
    }
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            let left = cell.starts_with(':');
            let right = cell.ends_with(':');
            let dashes = cell.trim_matches(':');
            (!dashes.is_empty() && dashes.chars().all(|c| c == '-')).then_some(
                match (left, right) {
                    (true, true) => Align::Center,
                    (false, true) => Align::Right,
                    _ => Align::Left,
                },
            )
        })
        .collect()
}

// Agents sometimes omit the divider. Require repeated, evenly spaced rows
// before treating ordinary text as a table, and keep the source untouched.
fn pipe_row(line: &str) -> bool {
    let line = line.trim();
    line.contains(" | ") || (line.starts_with('|') && line.ends_with('|'))
}
pub(super) fn tables(text: &str) -> Vec<Table> {
    let mut starts = Vec::new();
    let mut at = 0;
    for line in text.split('\n') {
        starts.push((at, line));
        at += line.len() + 1;
    }
    let mut tables = Vec::new();
    let mut index = 0;
    let mut fence = None;
    while index + 1 < starts.len() {
        let (start, header) = starts[index];
        let trimmed = header.trim_start();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
            index += 1;
            continue;
        }
        fence = ["```", "~~~"]
            .into_iter()
            .find(|marker| trimmed.starts_with(marker));
        if fence.is_some() || !header.contains('|') {
            index += 1;
            continue;
        };
        let divider = delimiter_row(starts[index + 1].1);
        let inferred = divider.is_none();
        if inferred && (!pipe_row(header) || header.starts_with("    ")) {
            index += 1;
            continue;
        }
        let header = cells(header);
        let align = divider.unwrap_or_else(|| vec![Align::Left; header.len()]);
        if header.len() != align.len() || (inferred && header.len() < 2) {
            index += 1;
            continue;
        }
        let mut end = index + usize::from(!inferred);
        let mut rows = Vec::new();
        while let Some((_, line)) = starts.get(end + 1)
            && line.contains('|')
            && !line.trim().is_empty()
        {
            let mut row = cells(line);
            if inferred
                && (!pipe_row(line) || row.len() != header.len() || delimiter_row(line).is_some())
            {
                break;
            }
            row.resize(header.len(), String::new());
            rows.push(row);
            end += 1;
        }
        if inferred && rows.len() < 2 {
            index += 1;
            continue;
        }
        let (last_start, last) = starts[end];
        tables.push(Table {
            lines: start..last_start + last.len(),
            header,
            align,
            rows,
        });
        index = end + 1;
    }
    tables
}

/// A box in a flow diagram, placed by column (steps from the start) and row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FlowNode {
    pub label: String,
    pub column: usize,
    pub row: usize,
}

/// A fenced ```flow block drawn as boxes and arrows. Each line is a chain
/// like `Idea -> Draft -> Ship`; a line without arrows is a lone box.
/// Mermaid's `A[Label] --> B` lines work too.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Flow {
    /// From the opening fence to the end of the closing fence.
    pub lines: Range<usize>,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<(usize, usize)>,
}

pub(super) const FLOW_FENCES: [&str; 3] = ["```flow", "```diagram", "```mermaid"];

#[cfg(test)]
pub(super) const FLOW_TEMPLATE: &str = "```flow\nIdea -> Draft -> Review\nReview -> Ship\n```";

fn flow_node(segment: &str) -> Option<(String, String)> {
    let segment = segment.trim().trim_end_matches(';').trim();
    if segment.is_empty() {
        return None;
    }
    for (open, close) in [('[', ']'), ('(', ')'), ('{', '}')] {
        if let Some(start) = segment.find(open)
            && segment.ends_with(close)
            && start > 0
        {
            let id = segment[..start].trim();
            let label = segment[start + 1..segment.len() - 1]
                .trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']' || c == '"')
                .trim();
            if !id.is_empty() && !label.is_empty() {
                return Some((id.to_owned(), plain(label)));
            }
        }
    }
    Some((segment.to_owned(), plain(segment)))
}

pub(super) fn flows(text: &str) -> Vec<Flow> {
    let mut flows = Vec::new();
    let mut at = 0;
    let mut open: Option<(usize, Vec<&str>)> = None;
    for line in text.split('\n') {
        let trimmed = line.trim();
        match &mut open {
            None if FLOW_FENCES.contains(&trimmed) => open = Some((at, Vec::new())),
            Some((start, body)) if trimmed == "```" => {
                let flow = layout_flow(*start..at + line.len(), body);
                if !flow.nodes.is_empty() {
                    flows.push(flow);
                }
                open = None;
            }
            Some((_, body)) => body.push(line),
            None => {}
        }
        at += line.len() + 1;
    }
    flows
}

fn layout_flow(lines: Range<usize>, body: &[&str]) -> Flow {
    let mut ids: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut edges = Vec::new();
    let mut index_of = |id: String, label: String, ids: &mut Vec<String>| -> usize {
        if let Some(index) = ids.iter().position(|known| *known == id) {
            if label != id {
                labels[index] = label;
            }
            index
        } else {
            ids.push(id);
            labels.push(label);
            ids.len() - 1
        }
    };
    for line in body {
        let lower = line.trim().to_lowercase();
        if lower.starts_with("flowchart") || lower.starts_with("graph") || lower.starts_with("%%") {
            continue;
        }
        let normalized = line
            .replace("-->", "\u{1}")
            .replace("==>", "\u{1}")
            .replace("->", "\u{1}")
            .replace("=>", "\u{1}")
            .replace('→', "\u{1}");
        let mut previous = None;
        for segment in normalized.split('\u{1}') {
            let Some((id, label)) = flow_node(segment) else {
                previous = None;
                continue;
            };
            let index = index_of(id, label, &mut ids);
            if let Some(from) = previous
                && from != index
                && !edges.contains(&(from, index))
            {
                edges.push((from, index));
            }
            previous = Some(index);
        }
        if ids.len() >= 40 {
            break;
        }
    }
    // Columns: the longest path from a box with nothing pointing at it.
    // Only arrows to boxes named later count, so an arrow looping back
    // to an earlier step is drawn without pushing it rightward.
    let mut columns = vec![0usize; ids.len()];
    for to in 0..ids.len() {
        for &(from, target) in &edges {
            if target == to && from < to {
                columns[to] = columns[to].max(columns[from] + 1);
            }
        }
    }
    let mut used = std::collections::HashMap::new();
    let nodes = labels
        .into_iter()
        .zip(columns)
        .map(|(label, column)| {
            let row = used.entry(column).or_insert(0usize);
            let node = FlowNode {
                label,
                column,
                row: *row,
            };
            *row += 1;
            node
        })
        .collect();
    Flow {
        lines,
        nodes,
        edges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, edits: &[(Range<usize>, String)]) -> String {
        let mut text = text.to_owned();
        for (range, replacement) in edits.iter().rev() {
            text.replace_range(range.clone(), replacement);
        }
        text
    }

    #[test]
    fn line_edits_preserve_inline_styles_and_markdown_lists() {
        use crate::marked_text::MarkEdit::*;
        let edit = |text: &str, at, key| edit_styled_text(text, at..at, key).unwrap();
        for (open, close) in [
            ("**", "**"),
            ("_", "_"),
            ("*", "*"),
            ("<u>", "</u>"),
            (INKS[4].1, "</span>"),
            ("**<u>", "</u>**"),
        ] {
            let text = format!("{open}ab{close}");
            let first = format!("{open}a{close}");
            assert_eq!(
                edit(&text, open.len() + 1, Enter).0,
                format!("{first}\n{open}b{close}")
            );
            assert_eq!(edit(&text, text.len(), Backspace).0, first);
            assert_eq!(edit(&first, 0, Delete), (String::new(), 0));
        }
        let italic = edit("_Christmas Week_", 10, Enter).0;
        assert_eq!(plain(&italic), "Christmas\n Week");
        assert_eq!(styled_runs(&italic).len(), 2);
        assert_eq!(edit("## **Title**", 5, Backspace), ("**Title**".into(), 0));
        assert_eq!(edit("- [x] **done**", 8, Backspace), ("**done**".into(), 0));
        assert_eq!(edit("9. **nine**", 9, Enter).0, "9. **nine**\n10. ");
        assert_eq!(
            edit("**Week 👩🏽‍💻**", "**Week 👩🏽‍💻**".len(), Backspace).0,
            "**Week **"
        );
        assert_eq!(
            edit_styled_text("**abc** hi <u>def</u>", 4..15, Delete)
                .unwrap()
                .0,
            "**ab**<u>ef</u>"
        );
        assert!(edit_styled_text("snake_case **open", 12..12, Delete).is_none());
    }

    #[test]
    fn recolor_part_of_a_run_and_clear_it_without_losing_bold() {
        let text = "- **Keep** this";
        let (edits, selection) = toggle_mark(text, 0..text.len(), Mark::Color(Some(1)));
        let painted = apply(text, &edits);
        assert_eq!(&painted[selection.clone()], "**Keep** this");
        let (edits, selection) = toggle_mark(
            &painted,
            selection.end - 4..selection.end,
            Mark::Color(Some(2)),
        );
        let changed = apply(&painted, &edits);
        assert_eq!(&changed[selection], "this");
        assert_eq!(styled_runs(&changed).len(), 3);
        let (edits, _) = toggle_mark(&changed, 0..changed.len(), Mark::Color(None));
        assert_eq!(apply(&changed, &edits), text);
    }

    #[test]
    fn finds_bold_italic_and_underline_without_mistaking_bullets_or_snake_case() {
        let text = "* **Bold** and _soft_ and *lean* <u>under</u> snake_case_name";
        let runs: Vec<_> = styled_runs(text)
            .into_iter()
            .map(|run| (run.mark, &text[run.inner]))
            .collect();
        assert_eq!(
            runs,
            vec![
                (Mark::Bold, "Bold"),
                (Mark::Italic, "soft"),
                (Mark::Italic, "lean"),
                (Mark::Underline, "under"),
            ]
        );
    }

    #[test]
    fn toggles_marks_on_words_selections_and_back_off() {
        let (edits, caret) = toggle_mark("say hi now", 5..5, Mark::Bold);
        assert_eq!(apply("say hi now", &edits), "say **hi** now");
        assert_eq!(caret, 7..7);
        let (edits, _) = toggle_mark("say hi now", 4..6, Mark::Italic);
        assert_eq!(apply("say hi now", &edits), "say _hi_ now");
        let (edits, selection) = toggle_mark("say _hi_ now", 5..7, Mark::Italic);
        assert_eq!(apply("say _hi_ now", &edits), "say hi now");
        assert_eq!(selection, 4..6);
        let (edits, _) = toggle_mark("- [ ] milk\n- eggs", 0..17, Mark::Underline);
        assert_eq!(
            apply("- [ ] milk\n- eggs", &edits),
            "- [ ] <u>milk</u>\n- <u>eggs</u>"
        );
    }

    #[test]
    fn checkbox_shortcuts_toggle_and_leave_links_and_headings_alone() {
        for marker in ["[]", "[ ]", "- []", "- [ ]"] {
            let edits = continue_list(&marker[..marker.len() - 1], marker, Some(marker.len()));
            assert_eq!(apply(marker, &edits), "- [ ] ");
        }
        for (input, expected) in [
            ("[] next", "[x] next"),
            ("  [x] done", "  [ ] done"),
            ("- []", "- [x]"),
        ] {
            let edit = toggle_checkbox(input, 0).expect("checkbox");
            assert_eq!(apply(input, &[edit]), expected);
        }
        assert_eq!(list_prefix("[question 2]"), None);
        assert_eq!(list_prefix("[x](url)"), None);
        assert_eq!(
            apply("[] next\n", &continue_list("[] next", "[] next\n", Some(8))),
            "[] next\n[ ] "
        );
    }

    #[test]
    fn enter_continues_each_kind_of_list_and_ends_on_an_empty_item() {
        let edits = continue_list("- a", "- a\n", Some(4));
        assert_eq!(apply("- a\n", &edits), "- a\n- ");
        let edits = continue_list("  - [x] done", "  - [x] done\n", Some(13));
        assert_eq!(apply("  - [x] done\n", &edits), "  - [x] done\n  - [ ] ");
        let edits = continue_list("9. nine", "9. nine\n", Some(8));
        assert_eq!(apply("9. nine\n", &edits), "9. nine\n10. ");
        let edits = continue_list("- a\n- ", "- a\n- \n", Some(7));
        assert_eq!(apply("- a\n- \n", &edits), "- a\n");
        assert!(continue_list("plain", "plain\n", Some(6)).is_empty());
    }

    #[test]
    fn list_shortcuts_add_swap_and_remove_markers() {
        let text = "milk\n\n- eggs";
        let edits = toggle_list(text, 0..text.len(), List::Task);
        assert_eq!(apply(text, &edits), "- [ ] milk\n\n- [ ] eggs");
        let checked = "- [ ] milk\n- [ ] eggs";
        let edits = toggle_list(checked, 0..checked.len(), List::Task);
        assert_eq!(apply(checked, &edits), "milk\neggs");
        let edits = toggle_list("a\nb", 0..3, List::Numbered);
        assert_eq!(apply("a\nb", &edits), "1. a\n2. b");
        let edits = toggle_list("x\ny", 2..2, List::Bullet);
        assert_eq!(apply("x\ny", &edits), "x\n- y");
    }

    #[test]
    fn indent_mixed_lists_preserves_text_and_selection_boundaries() {
        let text = "Intro\n• café\n- [X] Done\n\n  * Todo\n- Excluded";
        let end = text.find("- Excluded").expect("last line");
        let nested = apply(text, &indent_list(text, 0..end, false).expect("list"));
        assert_eq!(
            nested,
            "Intro\n    • café\n    - [X] Done\n\n      * Todo\n- Excluded"
        );
        assert_eq!(
            apply(
                &nested,
                &indent_list(&nested, 0..nested.len(), true).expect("outdent")
            ),
            text
        );
        assert!(indent_list("plain", 0..0, false).is_none());
        assert!(indent_list("- top", 2..2, true).expect("root").is_empty());
        assert_eq!(
            apply(
                "\t- [ ] ",
                &indent_list("\t- [ ] ", 7..7, true).expect("tab")
            ),
            "- [ ] "
        );
        let next = "    • café\n";
        assert_eq!(
            apply(
                next,
                &continue_list(next.trim_end(), next, Some(next.len()))
            ),
            "    • café\n    • "
        );
    }

    #[test]
    fn ticks_and_unticks_checkboxes() {
        let text = "intro\n- [ ] call Sam";
        let edit = toggle_checkbox(text, 6).expect("a checkbox");
        let ticked = apply(text, &[edit]);
        assert_eq!(ticked, "intro\n- [x] call Sam");
        let edit = toggle_checkbox(&ticked, 6).expect("a checkbox");
        assert_eq!(apply(&ticked, &[edit]), text);
        assert!(toggle_checkbox(text, 0).is_none());
    }

    #[test]
    fn editing_a_cell_preserves_the_rest_of_the_markdown() {
        let text = "| Name | Result |\n| --- | :---: |\n| **Café** \\| Site |  |";
        let mut changed = text.to_string();
        if let Some(range) = cell_range(text, 1, 1) {
            changed.replace_range(range, "Done");
        }
        assert_eq!(
            changed,
            "| Name | Result |\n| --- | :---: |\n| **Café** \\| Site | Done |"
        );
    }

    #[test]
    fn reads_pipe_tables_with_alignment_and_plain_cells() {
        let text = "Intro\n| Who | **Owns** |\n|:--|--:|\n| Ada | `docs` |\n| Sam |\nAfter";
        let found = tables(text);
        assert_eq!(found.len(), 1);
        let table = &found[0];
        assert_eq!(
            &text[table.lines.clone()],
            "| Who | **Owns** |\n|:--|--:|\n| Ada | `docs` |\n| Sam |"
        );
        assert_eq!(table.header, vec!["Who", "Owns"]);
        assert_eq!(table.align, vec![Align::Left, Align::Right]);
        assert_eq!(table.rows, vec![vec!["Ada", "docs"], vec!["Sam", ""]]);
        assert!(tables("a | b\nnot a divider").is_empty());
    }

    #[test]
    fn report_without_divider_keeps_all_rows_editable() {
        let report = "Transition | Last 90 days | Previous 90 days | Change\nInterest → Trial | 20 | 15 | +5\nTrial → Paid | 12 | 10 | +2";
        let text = format!("Funnel assessment\n\n{report}\n\nEvidence");
        let found = tables(&text);
        assert_eq!(found.len(), 1);
        let table = &found[0];
        assert_eq!(&text[table.lines.clone()], report);
        assert_eq!(table.rows.len(), 2);
        for (row, cells) in std::iter::once(&table.header)
            .chain(&table.rows)
            .enumerate()
        {
            for (column, content) in cells.iter().enumerate() {
                assert_eq!(
                    cell_range(report, row, column).and_then(|range| report.get(range)),
                    Some(content.as_str())
                );
            }
        }
        assert!(tables(&format!("```sh\n{report}\n```")).is_empty());
        assert!(tables("A | B\nX | Y\nZ | A | B").is_empty());
        assert!(tables("a || b\nx || y\ny || z").is_empty());
    }

    #[test]
    fn headings_hide_their_hashes() {
        assert_eq!(heading("## Next steps"), Some((3, 2)));
        assert_eq!(heading("#hashtag"), None);
    }

    #[test]
    fn flow_blocks_become_boxes_in_columns() {
        let text = "Plan\n```flow\nIdea -> Draft -> Review\nReview -> Ship\nReview -> Draft\nNotes\n```\nafter";
        let flows = flows(text);
        assert_eq!(flows.len(), 1);
        let flow = &flows[0];
        assert_eq!(
            &text[flow.lines.clone()],
            "```flow\nIdea -> Draft -> Review\nReview -> Ship\nReview -> Draft\nNotes\n```"
        );
        let place = |label: &str| {
            flow.nodes
                .iter()
                .find(|node| node.label == label)
                .map(|node| (node.column, node.row))
        };
        assert_eq!(place("Idea"), Some((0, 0)));
        assert_eq!(place("Draft"), Some((1, 0)));
        assert_eq!(place("Review"), Some((2, 0)));
        assert_eq!(place("Ship"), Some((3, 0)));
        assert_eq!(place("Notes"), Some((0, 1)));
        assert_eq!(
            flow.edges.len(),
            4,
            "the loop back to Draft is kept as an arrow"
        );
    }

    #[test]
    fn mermaid_labels_unclosed_fences_and_empty_blocks() {
        let flow = &flows(
            "```mermaid\nflowchart LR\n  A[User signs up] --> B{Verified?}\n  B --> C(Welcome)\n```",
        )[0];
        let labels: Vec<_> = flow.nodes.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["User signs up", "Verified?", "Welcome"]);
        assert_eq!(flow.edges, [(0, 1), (1, 2)]);
        assert!(flows("```flow\nA -> B").is_empty());
        assert!(flows("```flow\n\n```").is_empty());
        assert_eq!(flows(FLOW_TEMPLATE)[0].nodes.len(), 4);
    }
}
