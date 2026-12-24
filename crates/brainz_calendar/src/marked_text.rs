use std::ops::Range;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Styled<M> {
    pub mark: M,
    pub open: Range<usize>,
    pub inner: Range<usize>,
    pub close: Range<usize>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum MarkEdit {
    Enter,
    Backspace,
    Delete,
    PreviousWord,
    NextWord,
    LineStart,
    LineEnd,
}

/// Folded delimiters have zero width on screen but occupy bytes in the editor.
/// Make one edit in visible coordinates, then put each surviving delimiter
/// back on the same line as its text. Never try to repair unpaired literal stars.
pub(crate) fn edit<M>(
    text: &str,
    selection: Range<usize>,
    key: MarkEdit,
    runs: &[Styled<M>],
    continue_list: impl FnOnce(&str) -> Option<String>,
) -> Option<(String, usize)> {
    use unicode_segmentation::UnicodeSegmentation as _;

    if runs.is_empty() {
        return None;
    }
    let mut cuts: Vec<_> = runs
        .iter()
        .flat_map(|run| [&run.open, &run.close])
        .collect();
    cuts.sort_by_key(|cut| cut.start);
    let mut visible = String::with_capacity(text.len());
    let mut last = 0;
    let mut offsets = std::collections::HashMap::new();
    for cut in &cuts {
        visible.push_str(text.get(last..cut.start)?);
        offsets.insert(cut.start, visible.len());
        last = cut.end;
    }
    visible.push_str(text.get(last..)?);
    let position = |offset: usize| {
        offset
            - cuts
                .iter()
                .map(|cut| offset.min(cut.end).saturating_sub(cut.start))
                .sum::<usize>()
    };
    let mut start = position(selection.start);
    let mut end = position(selection.end);
    let empty_mark = runs
        .iter()
        .any(|run| run.inner.is_empty() && offsets[&run.open.start] == start);
    if start == end && !empty_mark {
        match key {
            MarkEdit::Backspace => {
                start = visible
                    .get(..start)?
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(start, |(index, _)| index)
            }
            MarkEdit::Delete => {
                end += visible
                    .get(end..)?
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
            }
            MarkEdit::PreviousWord | MarkEdit::LineStart => {
                let line = visible.get(..start)?.rsplit('\n').next()?;
                let from = if key == MarkEdit::PreviousWord {
                    line.split_word_bound_indices()
                        .rev()
                        .find(|(_, part)| !part.trim().is_empty())
                        .map_or(0, |(i, _)| i)
                } else {
                    0
                };
                start = start.saturating_sub((line.len() - from).max(1));
            }
            MarkEdit::NextWord | MarkEdit::LineEnd => {
                let line = visible.get(end..)?.split('\n').next()?;
                let count = if key == MarkEdit::NextWord {
                    line.split_word_bound_indices()
                        .find(|(_, part)| !part.trim().is_empty())
                        .map_or(line.len(), |(i, part)| i + part.len())
                } else {
                    line.len()
                };
                end = (end + count.max(1)).min(visible.len());
            }
            MarkEdit::Enter => {}
        }
    }
    if !runs
        .iter()
        .any(|run| offsets[&run.open.start] <= end && start <= offsets[&run.close.start])
    {
        return None;
    }
    let mut insertion = String::new();
    if key == MarkEdit::Enter {
        insertion.push('\n');
        let previous = visible.get(..start)?.rsplit('\n').next()?;
        if let Some(prefix) = continue_list(previous) {
            insertion.push_str(&prefix);
        }
    }
    let caret = start + insertion.len();
    visible.replace_range(start..end, &insertion);
    let mut markers = Vec::new();
    for run in runs {
        let left = offsets[&run.open.start];
        let right = offsets[&run.close.start];
        let mut wrap = |a: usize, b: usize| {
            let open = &text[run.open.clone()];
            let close = &text[run.close.clone()];
            // Markdown emphasis cannot border whitespace or sit inside a word.
            // Use the inline tag only where a split or join would expose it.
            let (open, close) = if matches!(open, "_" | "*")
                && left <= end
                && right >= start
                && (visible[a..b].starts_with(char::is_whitespace)
                    || visible[a..b].ends_with(char::is_whitespace)
                    || visible[..a].ends_with(char::is_alphanumeric)
                    || visible[b..].starts_with(char::is_alphanumeric)
                    || visible[..a].ends_with(['_', '*'])
                    || visible[b..].starts_with(['_', '*']))
            {
                ("<i>", "</i>")
            } else {
                (open, close)
            };
            markers.push((a, run.open.start, open));
            markers.push((b, run.close.start, close));
        };
        if right < start {
            wrap(left, right);
        } else if left > end {
            wrap(caret + (left - end), caret + (right - end));
        } else if left < start && right > end && key != MarkEdit::Enter {
            wrap(left, caret + (right - end));
        } else {
            if left < start {
                wrap(left, start);
            }
            if right > end {
                wrap(caret, caret + (right - end));
            }
        }
    }
    markers.sort_by_key(|(at, order, _)| (*at, *order));
    let mut output = String::with_capacity(text.len() + insertion.len());
    let mut cursor = caret;
    let mut previous = 0;
    for (at, _, marker) in markers {
        output.push_str(visible.get(previous..at)?);
        output.push_str(marker);
        if at < caret || (at == caret && key == MarkEdit::Enter) {
            cursor += marker.len();
        }
        previous = at;
    }
    output.push_str(visible.get(previous..)?);
    Some((output, cursor))
}

/// The one edit that turns `old` into `new`: everything between their
/// shared start and shared end. Keeps links folded into chips elsewhere in
/// the note untouched.
pub(crate) fn minimal_edit(old: &str, new: &str) -> (std::ops::Range<usize>, String) {
    let prefix = old
        .char_indices()
        .zip(new.chars())
        .find(|((_, a), b)| a != b)
        .map(|((at, _), _)| at)
        .unwrap_or(old.len().min(new.len()));
    let prefix = (0..=prefix)
        .rev()
        .find(|at| old.is_char_boundary(*at) && new.is_char_boundary(*at))
        .unwrap_or(0);
    let mut suffix = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    suffix = suffix.min(old.len() - prefix).min(new.len() - prefix);
    (
        prefix..old.len() - suffix,
        new[prefix..new.len() - suffix].to_owned(),
    )
}

#[cfg(target_os = "macos")]
pub(crate) use bindings::{MarkedEditor, capture};

#[cfg(target_os = "macos")]
mod bindings {
    use super::{MarkEdit, minimal_edit};
    use editor::{Editor, MultiBufferOffset, actions};
    use gpui::{App, Context, Entity, Focusable as _, InteractiveElement, Window};
    use std::ops::Range;

    pub(crate) trait MarkedEditor: 'static {
        fn editable(&self) -> Option<&Entity<Editor>>;
        fn transform(text: &str, selection: Range<usize>, key: MarkEdit)
        -> Option<(String, usize)>;
    }

    pub(crate) fn capture<T: MarkedEditor, E: InteractiveElement>(
        element: E,
        cx: &Context<T>,
    ) -> E {
        element
            .capture_action(listener::<T, actions::Delete>(MarkEdit::Delete, cx))
            .capture_action(listener::<T, actions::Backspace>(MarkEdit::Backspace, cx))
            .capture_action(listener::<T, actions::Newline>(MarkEdit::Enter, cx))
            .capture_action(listener::<T, actions::DeleteToPreviousWordStart>(
                MarkEdit::PreviousWord,
                cx,
            ))
            .capture_action(listener::<T, actions::DeleteToNextWordEnd>(
                MarkEdit::NextWord,
                cx,
            ))
            .capture_action(listener::<T, actions::DeleteToBeginningOfLine>(
                MarkEdit::LineStart,
                cx,
            ))
            .capture_action(listener::<T, actions::DeleteToEndOfLine>(
                MarkEdit::LineEnd,
                cx,
            ))
    }

    fn listener<T: MarkedEditor, A: 'static>(
        key: MarkEdit,
        cx: &Context<T>,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, window, cx| {
            if let Some(editor) = this.editable()
                && editor.focus_handle(cx).is_focused(window)
                && apply::<T>(editor, key, window, cx)
            {
                cx.stop_propagation();
            } else {
                cx.propagate();
            }
        })
    }

    fn apply<T: MarkedEditor>(
        editor: &Entity<Editor>,
        key: MarkEdit,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        editor.update(cx, |editor, cx| {
            if editor.read_only(cx) || editor.selections.count() != 1 {
                return false;
            }
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let range = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            let Some((new, caret)) = T::transform(&text, range.start.0..range.end.0, key) else {
                return false;
            };
            if new == text {
                return true;
            }
            let (range, replacement) = minimal_edit(&text, &new);
            editor.finalize_last_transaction(cx);
            editor.transact(window, cx, |editor, window, cx| {
                editor.edit(
                    [(
                        MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                        replacement,
                    )],
                    cx,
                );
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([MultiBufferOffset(caret)..MultiBufferOffset(caret)])
                });
            });
            editor.finalize_last_transaction(cx);
            true
        })
    }
}
