use super::*;

#[derive(Default, Debug, PartialEq)]
pub(super) struct Page {
    pub text: String,
    pub sources: Vec<String>,
}

impl Page {
    pub fn parse(body: &str) -> Self {
        let mut page = Self::default();
        let mut fence = false;
        let lines = body.lines().collect::<Vec<_>>();
        let mut index = 0;
        while let Some(line) = lines.get(index) {
            let trimmed = line.trim();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                fence = !fence;
            }
            let label = trimmed
                .trim_start_matches('#')
                .trim()
                .trim_start_matches("**");
            if !fence && let Some(rest) = label.strip_prefix("Sources") {
                let rest = rest.trim_start_matches("**").trim();
                let inline = rest
                    .strip_prefix([':', '—', '–', '-'])
                    .map(|s| s.trim_start_matches("**").trim());
                if let Some(value) = inline.filter(|s| !s.is_empty()) {
                    page.add(value);
                    index += 1;
                    if page.text.ends_with("\n\n")
                        && lines.get(index).is_some_and(|line| line.trim().is_empty())
                    {
                        index += 1;
                    }
                    continue;
                }
                if rest.is_empty() || inline.is_some() {
                    let mut end = index + 1;
                    let mut refs = Vec::new();
                    while let Some(next) = lines.get(end) {
                        let next = next.trim();
                        if !next.is_empty() {
                            let item = next
                                .strip_prefix("- ")
                                .or_else(|| next.strip_prefix("* "))
                                .or_else(|| next.strip_prefix("• "));
                            if next.starts_with('#')
                                || (item.is_none()
                                    && !next.contains(".md")
                                    && !next.contains("https://"))
                            {
                                break;
                            }
                            refs.push(item.unwrap_or(next));
                        }
                        end += 1;
                    }
                    if !refs.is_empty() {
                        for reference in refs {
                            page.add(reference);
                        }
                        index = end;
                        continue;
                    }
                }
            }
            page.text.push_str(line);
            if index + 1 < lines.len() || body.ends_with('\n') {
                page.text.push('\n');
            }
            index += 1;
        }
        if page.sources.is_empty() {
            page.text = body.to_owned();
        } else {
            page.text.truncate(page.text.trim_end().len());
        }
        page
    }

    fn add(&mut self, value: &str) {
        if !self.sources.iter().any(|s| s == value) {
            self.sources.push(value.to_owned());
        }
    }

    pub fn markdown(&self) -> String {
        let mut result = self.text.clone();
        if !self.sources.is_empty() {
            result.push_str("\n\n## Sources");
            for source in &self.sources {
                result.push_str("\n- ");
                result.push_str(source);
            }
        }
        result
    }
}

pub(in crate::capture_menu::result_note) struct Revision {
    key: String,
    previous: String,
    body: String,
    pub editor: Entity<Editor>,
    pub sources: Vec<String>,
    _animation: Option<gpui::Task<()>>,
}

struct Comparison {
    original: String,
    edits: Vec<(Range<usize>, Arc<str>)>,
    characters: usize,
}

impl Comparison {
    fn new(original: String, revised: &str) -> Self {
        let edits = language::text_diff(&original, revised);
        let characters = edits.iter().map(|(_, text)| text.chars().count()).sum();
        Self {
            original,
            edits,
            characters,
        }
    }

    fn draw(
        &self,
        editor: &Entity<Editor>,
        mut remaining: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut text = String::new();
        let mut start = 0;
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for (range, replacement) in &self.edits {
            text.push_str(&self.original[start..range.start]);
            if !range.is_empty() {
                let before = text.len();
                text.push_str(&self.original[range.clone()]);
                removed.push(before..text.len());
            }
            let before = text.len();
            for character in replacement.chars().take(remaining) {
                text.push(character);
                remaining -= 1;
            }
            if text.len() > before {
                added.push(before..text.len());
            }
            start = range.end;
        }
        text.push_str(&self.original[start..]);
        // Never register a preview for autosave or fetch URLs from an unaccepted edit.
        editor.update(cx, |editor, cx| {
            editor.set_text(text, window, cx);
            let buffer = editor.buffer().read(cx).snapshot(cx);
            for (index, ranges, style) in [
                (
                    100,
                    added,
                    gpui::HighlightStyle {
                        background_color: Some(rgb(0xffed91).into()),
                        ..Default::default()
                    },
                ),
                (
                    101,
                    removed,
                    gpui::HighlightStyle {
                        color: Some(rgb(0x98654e).into()),
                        strikethrough: Some(gpui::StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        }),
                        ..Default::default()
                    },
                ),
            ] {
                let key = editor::HighlightKey::BrainzInk(index);
                editor.clear_highlights(key, cx);
                editor.highlight_text(
                    key,
                    ranges
                        .into_iter()
                        .map(|range| {
                            buffer.anchor_after(MultiBufferOffset(range.start))
                                ..buffer.anchor_before(MultiBufferOffset(range.end))
                        })
                        .collect(),
                    style,
                    cx,
                );
            }
        });
    }
}

impl ResultNote {
    pub(in crate::capture_menu::result_note) fn preview_revision(
        &mut self,
        key: String,
        previous: String,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(brief) = &mut self.brief else { return };
        if brief.revision.is_some() {
            brief.message =
                Some("Review the proposed edit first. The latest reply is in chat.".into());
            cx.notify();
            return;
        }
        if self.dirty
            || brief.selected != key
            || !brief.current().is_some_and(|p| p.body == previous)
        {
            brief.message = Some("The document changed. Your suggestion is in chat.".into());
            cx.notify();
            return;
        }
        let mut proposed = Page::parse(body.strip_prefix(&brief.prefix).unwrap_or(&body));
        let original = Page::parse(previous.strip_prefix(&brief.prefix).unwrap_or(&previous));
        for source in &original.sources {
            proposed.add(source);
        }
        if original == proposed || proposed.text.trim().is_empty() {
            brief.message = Some("No changes proposed.".into());
            cx.notify();
            return;
        }
        let editor = note_editor("", true, window, cx);
        brief.paper_editor(&editor, cx);
        let comparison = Comparison::new(original.text, &proposed.text);
        let frames = if cx.reduce_motion() {
            1
        } else {
            comparison.characters.clamp(1, 30)
        };
        comparison.draw(&editor, comparison.characters.div_ceil(frames), window, cx);
        let animation = (frames > 1).then(|| {
            let preview = editor.clone();
            cx.spawn_in(window, async move |_, cx| {
                for step in 2..=frames {
                    cx.background_executor()
                        .timer(Duration::from_millis(28))
                        .await;
                    if cx
                        .update(|window, cx| {
                            comparison.draw(
                                &preview,
                                (comparison.characters * step).div_ceil(frames),
                                window,
                                cx,
                            )
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        self.insert = None;
        if compact(window) {
            brief.open = false;
            brief.auto_chat = false;
            brief.outline = false;
        }
        if compact(window) || self.editor.focus_handle(cx).is_focused(window) {
            window.focus(&editor.focus_handle(cx), cx);
        }
        brief.revision = Some(Revision {
            key,
            previous,
            body: format!("{}{}", brief.prefix, proposed.markdown()),
            editor,
            sources: proposed.sources,
            _animation: animation,
        });
        brief.message = None;
        cx.notify();
    }
    pub(super) fn append_revision(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(brief) = &mut self.brief
            && let Some(revision) = &mut brief.revision
        {
            let prefix = &brief.prefix;
            let mut original = Page::parse(
                revision
                    .previous
                    .strip_prefix(prefix)
                    .unwrap_or(&revision.previous),
            );
            let proposed =
                Page::parse(revision.body.strip_prefix(prefix).unwrap_or(&revision.body));
            if !proposed
                .text
                .starts_with(&format!("{}\n", original.text.trim_end()))
            {
                original.text = format!(
                    "{}\n\n{}",
                    original.text.trim_end(),
                    proposed.text.trim_start()
                );
                for source in &proposed.sources {
                    original.add(source);
                }
                revision.body = format!("{prefix}{}", original.markdown());
            }
        }
        self.finish_revision(true, window, cx);
    }

    pub(in crate::capture_menu::result_note) fn finish_revision(
        &mut self,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(brief) = &mut self.brief else { return };
        let Some(revision) = brief.revision.take() else {
            return;
        };
        if accept {
            if self.dirty
                || brief.selected != revision.key
                || !brief.current().is_some_and(|p| p.body == revision.previous)
            {
                brief.message = Some("The document changed. Your suggestion is in chat.".into());
            } else {
                self.update_part(
                    revision.key,
                    Change::Revise {
                        previous: revision.previous,
                        body: revision.body,
                    },
                    window,
                    cx,
                );
            }
        } else {
            brief.message = None;
            self.focus(window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collects_sources_across_topics_without_eating_text_or_code() {
        let page = Page::parse(
            "First\n\nSources — a.md, b.md\n\n## Next\n```\nSources: example\n```\n\n## Sources\n- c.md\n- c.md",
        );
        assert_eq!(page.sources, ["a.md, b.md", "c.md"]);
        assert_eq!(page.text, "First\n\n## Next\n```\nSources: example\n```");
        assert_eq!(Page::parse(&page.markdown()), page);
        assert_eq!(Page::parse("Sources matter\n").text, "Sources matter\n");
    }
}
