//! Presentation of assistant turns in the paper's chat column. Keep the
//! original Markdown for copy, revision, Slack drafts and document edits.
use super::*;
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownOptions, MarkdownStyle};

struct Reply {
    original: String,
    body: Entity<Markdown>,
    preview_end: Option<usize>,
    expanded: bool,
    paths: Vec<String>,
}

// Only shorten an unambiguous file bibliography at the end of the reply.
// Let Markdown handle URLs, annotations, mixed lists and inline citations.
fn split_files(text: &str) -> Page {
    let mut page = Page::parse(text);
    if text.starts_with(&page.text) && !page.sources.is_empty() {
        let paths = page
            .sources
            .iter()
            .map(|source| {
                let path = source
                    .strip_prefix('`')
                    .and_then(|s| s.strip_suffix('`'))
                    .unwrap_or(source);
                let (_, name) = path.rsplit_once('/')?;
                (name.to_ascii_lowercase().ends_with(".md")
                    && !path.contains("://")
                    && !path.contains(['`', '[', ']', '\n']))
                .then(|| path.to_owned())
            })
            .collect::<Option<Vec<_>>>();
        if let Some(paths) = paths {
            page.sources = paths;
            return page;
        }
    }
    Page {
        text: text.to_owned(),
        sources: Vec::new(),
    }
}

// Fold only at paragraph boundaries so formatting and code stay intact.
fn preview_end(text: &str) -> Option<usize> {
    if text.split_whitespace().nth(79).is_none() {
        return None;
    }
    let mut end = None;
    let mut words = 0;
    let mut offset = 0;
    for paragraph in text.split("\n\n") {
        if paragraph.contains("```") || paragraph.contains("~~~") {
            break;
        }
        words += paragraph.split_whitespace().count();
        if words > 60 {
            break;
        }
        offset += paragraph.len();
        if !paragraph.trim().is_empty() && !paragraph.trim_start().starts_with('#') {
            end = Some(offset);
        }
        offset += 2;
    }
    end
}

impl Reply {
    fn new(text: &str, cx: &mut App) -> Self {
        let page = split_files(text);
        let preview_end = preview_end(&page.text);
        let shown = preview_end.map_or(page.text.as_str(), |end| &page.text[..end]);
        let body = cx.new(|cx| {
            Markdown::new_with_options(
                shown.to_owned().into(),
                None,
                None,
                MarkdownOptions {
                    parse_html: false,
                    render_mermaid_diagrams: false,
                    ..Default::default()
                },
                cx,
            )
        });
        Self {
            original: text.to_owned(),
            body,
            preview_end,
            expanded: false,
            paths: page.sources,
        }
    }
}

fn paper_style(window: &Window, cx: &App) -> MarkdownStyle {
    let mut style = MarkdownStyle::themed(MarkdownFont::Agent, window, cx);
    // The paper stays light even when the surrounding app is dark.
    style.base_text_style.font_family = "Google Sans".into();
    style.base_text_style.font_size = px(14.).into();
    style.base_text_style.color = rgb(INK).into();
    style.container_style.text.color = Some(rgb(INK).into());
    style.heading.text.color = Some(rgb(INK).into());
    style.inline_code.color = Some(rgb(INK).into());
    style.block_quote.color = Some(rgb(INK).into());
    style.base_text_style.line_height = px(21.).into();
    style.paragraph_line_height = px(21.).into();
    style.paragraph_spacing = px(9.);
    style.list_spacing = px(6.);
    style.soft_break_as_hard_break = false;
    style.selection_background_color = rgb(0xcadfff).into();
    style.link_pills = false;
    style.link.color = Some(rgb(0x3455ae).into());
    style.link.background_color = None;
    style.link.underline = None;
    style.inline_code.font_size = Some(px(12.).into());
    style.inline_code.background_color = Some(rgb(0xe7edf6).into());
    style.code_block.background = Some(gpui::white().into());
    style.code_block.border_color = Some(rgb(RULE).into());
    style.code_block.text.color = Some(rgb(INK).into());
    style.code_block.text.font_size = Some(px(12.).into());
    style.block_quote_border_color = rgb(0xb2c2dd).into();
    style.rule_color = rgb(RULE).into();
    style.table_header_background = Some(rgb(0xe7edf6).into());
    style.chat_tables = false;
    style.table_cell_padding = gpui::point(px(7.), px(5.));
    style
}

pub(super) fn answer(
    key: &str,
    text: &str,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(
        SharedString::from(format!("paper-reply-{key}")),
        cx,
        |_, cx| Reply::new(text, cx),
    );
    if state.read(cx).original != text {
        state.update(cx, |reply, cx| *reply = Reply::new(text, cx));
    }
    let reply = state.read(cx);
    let mut column = v_flex().w_full().min_w_0().gap_2().flex_none();
    if !reply.body.read(cx).source().is_empty() {
        column = column.child(
            div()
                .w_full()
                .min_w_0()
                .debug_selector(|| "paper-chat-markdown".into())
                .child(
                    MarkdownElement::new(reply.body.clone(), paper_style(window, cx))
                        .selection_scroll_handle(scroll.clone())
                        .on_url_click(|url, _, cx| {
                            if let Some(link) = dot_work::external(&url) {
                                cx.open_url(link.as_str());
                            }
                        }),
                ),
        );
    }
    if let Some(end) = reply.preview_end {
        let state = state.clone();
        let label = if reply.expanded {
            "Show less"
        } else {
            "Show more"
        };
        column = column.child(
            h_flex().debug_selector(|| "toggle-reply".into()).child(
                Button::new(SharedString::from(format!("fold-{key}")), label)
                    .size(ButtonSize::Compact)
                    .color(ink(0x3455ae))
                    .on_click(move |_, _, cx| {
                        state.update(cx, |reply, cx| {
                            reply.expanded = !reply.expanded;
                            let mut text = split_files(&reply.original).text;
                            if !reply.expanded {
                                text.truncate(end);
                            }
                            reply
                                .body
                                .update(cx, |body, cx| body.reset(text.into(), cx));
                            cx.notify();
                        });
                    }),
            ),
        );
    }
    if !reply.paths.is_empty() {
        let mut sources = v_flex()
            .w_full()
            .min_w_0()
            .gap_0p5()
            .pt_2()
            .border_t_1()
            .border_color(rgb(RULE))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(MUTED))
                    .child("Sources"),
            );
        for (i, path) in reply.paths.iter().enumerate() {
            let name = path.rsplit('/').next().unwrap_or(path);
            let copy = path.clone();
            sources = sources.child(
                h_flex()
                    .id(SharedString::from(format!("paper-source-{key}-{i}")))
                    .debug_selector(move || format!("paper-source-{i}"))
                    .w_full()
                    .min_w_0()
                    .h(px(26.))
                    .px_1()
                    .gap_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|row| row.bg(rgb(0xe7edf6)))
                    .tooltip(Tooltip::text(format!("{path}\nClick to copy path")))
                    .child(
                        Icon::new(IconName::File)
                            .size(IconSize::XSmall)
                            .color(ink(MUTED)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(13.))
                            .text_color(rgb(INK))
                            .child(name.to_owned()),
                    )
                    .child(
                        Icon::new(IconName::Copy)
                            .size(IconSize::XSmall)
                            .color(ink(MUTED)),
                    )
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }),
            );
        }
        column = column.child(sources);
    }
    column.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_preview_ends_before_a_heading_or_fence() {
        let intro = "Try **these options**.";
        let details = "Use a task-based home screen. ".repeat(20);
        let text = format!("{intro}\n\n## Next steps\n\n{details}");
        assert_eq!(preview_end(&text), Some(intro.len()));
        assert_eq!(preview_end(intro), None);
        assert_eq!(preview_end(&format!("~~~\n{details}\n\nmore\n~~~")), None);
    }

    #[test]
    fn compact_sources_preserve_paths_and_markdown() {
        let body = "I found **the guide**.\n\nSee `Settings`.";
        let path = "team/wiki/strategy/attachments/my-user-guide-2026-12-18.md";
        let reply = format!("{body}\n\n**Sources**\n- `{path}`\n- team/docs/overview.md");
        let page = split_files(&reply);
        assert_eq!(page.text, body);
        assert_eq!(page.sources, [path, "team/docs/overview.md"]);
    }

    #[test]
    fn keep_code_links_and_annotated_sources_in_context() {
        for text in [
            "Example\n```\nSources\n- team/path.md\n```",
            "## Sources\n- [Guide](https://example.org/guide.md)\n- team/path.md",
            "Sources\n- `team/path.md` (draft)",
            "Sources\n- team/path.md\n\nMore **context**.",
        ] {
            let page = split_files(text);
            assert_eq!(page.text, text);
            assert!(page.sources.is_empty());
        }
    }
}
