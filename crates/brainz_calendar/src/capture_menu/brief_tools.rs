use super::*;
use brief_format::{List, Mark};
use ui::Tooltip;

pub(super) enum Insert {
    Color,
    Link {
        range: Range<usize>,
        original: String,
        label: Entity<Editor>,
        url: Entity<Editor>,
        invalid: bool,
    },
    Table {
        columns: usize,
        rows: usize,
    },
}

fn grid(columns: usize, rows: usize) -> String {
    let row = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let mut lines = vec![
        row((1..=columns)
            .map(|column| format!("Column {column}"))
            .collect()),
        row(vec!["---".into(); columns]),
    ];
    lines.extend((1..rows).map(|_| row(vec![String::new(); columns])));
    lines.join("\n")
}

fn field(text: &str, hint: &'static str, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        editor.set_placeholder_text(hint, window, cx);
        editor.set_text(text.to_owned(), window, cx);
        editor
    })
}

fn web_url(text: &str) -> bool {
    !text.contains(char::is_whitespace)
        && url::Url::parse(text).is_ok_and(|url| {
            matches!(url.scheme(), "https" | "http")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

impl ResultNote {
    pub(super) fn insert_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = self.editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            (
                editor.text(cx),
                editor
                    .selections
                    .newest::<MultiBufferOffset>(&snapshot)
                    .range(),
            )
        });
        let mut range = selection.start.0..selection.end.0;
        let mut label = text.get(range.clone()).unwrap_or_default().to_owned();
        let mut url = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| web_url(text.trim()))
            .unwrap_or_default();
        if let Some(link) = crate::sticky_links::find(&text)
            .into_iter()
            .find(|link| link.range.start <= range.start && range.end <= link.range.end)
        {
            range = link.range;
            label = link.name.unwrap_or_default();
            url = link.url;
        }
        let label = field(&label, "Display text", window, cx);
        let url = field(&url, "https://…", window, cx);
        window.focus(&url.focus_handle(cx), cx);
        self.insert = Some(Insert::Link {
            range,
            original: text,
            label,
            url,
            invalid: false,
        });
        cx.notify();
    }
    pub(super) fn open_table(&mut self, cx: &mut Context<Self>) {
        self.insert = Some(Insert::Table {
            columns: 3,
            rows: 3,
        });
        cx.notify();
    }
    pub(super) fn cancel_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }
    pub(super) fn apply_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.insert {
            Some(Insert::Link {
                range,
                original,
                label,
                url,
                invalid,
            }) => {
                let url = url.read(cx).text(cx);
                let url = url.trim();
                let label = label.read(cx).text(cx);
                if !web_url(url)
                    || label.contains(['[', ']'])
                    || *original != self.editor.read(cx).text(cx)
                {
                    *invalid = true;
                    cx.notify();
                    return;
                }
                let label = if label.trim().is_empty() {
                    url
                } else {
                    label.trim()
                };
                let url = url.replace('(', "%28").replace(')', "%29");
                let value = format!("[{label}]({url})");
                let at = MultiBufferOffset(range.start + value.len());
                self.editor.update(cx, |editor, cx| {
                    editor.transact(window, cx, |editor, window, cx| {
                        editor.edit(
                            [(
                                MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                                value,
                            )],
                            cx,
                        );
                        editor.change_selections(Default::default(), window, cx, |selections| {
                            selections.select_ranges([at..at])
                        });
                    });
                });
            }
            Some(Insert::Table { columns, rows }) => {
                let block = grid(*columns, *rows);
                self.insert_block(&block, window, cx);
            }
            Some(Insert::Color) => {}
            None => return,
        }
        self.cancel_insert(window, cx);
    }

    fn picker(&self, insert: &Insert, cx: &Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let (border, accent, surface) =
            (colors.border, colors.text_accent, colors.element_background);
        let mut panel = v_flex().p_2().gap_1().border_t_1().border_color(border);
        match insert {
            Insert::Color => {
                let mut palette = h_flex()
                    .w_full()
                    .max_w(px(472.))
                    .flex_wrap()
                    .justify_between()
                    .px_1()
                    .py_1()
                    .bg(surface)
                    .rounded_lg();
                for index in 0..=brief_format::INKS.len() {
                    let choice = index.checked_sub(1);
                    let (label, color) =
                        choice.map_or(("Default text", 0xffffff), |i| ui::BRAINZ_TAB_COLORS[i]);
                    palette = palette.child(
                        ui::ButtonLike::new(("text-ink", index))
                            .size(ButtonSize::None)
                            .width(px(26.))
                            .height(px(28.).into())
                            .tooltip(Tooltip::text(label))
                            .aria_label(label)
                            .tab_index(0_isize)
                            .child(
                                div()
                                    .size(px(17.))
                                    .rounded_full()
                                    .bg(gpui::rgb(color))
                                    .border_1()
                                    .border_color(border)
                                    .when(choice.is_none(), |swatch| {
                                        swatch
                                            .text_center()
                                            .text_size(px(11.))
                                            .text_color(gpui::black())
                                            .child("A")
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.insert = None;
                                this.toggle_mark(Mark::Color(choice), window, cx);
                            })),
                    );
                }
                return palette
                    .child(IconButton::new("close-ink", IconName::Close).on_click(
                        cx.listener(|this, _, window, cx| this.cancel_insert(window, cx)),
                    ))
                    .into_any_element();
            }
            Insert::Link {
                label,
                url,
                invalid,
                ..
            } => {
                for (name, input) in [("Text", label), ("URL", url)] {
                    panel = panel.child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(46.))
                                    .child(Label::new(name).size(LabelSize::Small)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .rounded_md()
                                    .p_1()
                                    .border_1()
                                    .border_color(border)
                                    .bg(surface)
                                    .child(input.clone()),
                            ),
                    );
                }
                if *invalid {
                    panel = panel.child(
                        Label::new(
                            "Check the web address and display text. Reopen if the note changed.",
                        )
                        .size(LabelSize::Small)
                        .color(Color::Error),
                    );
                }
            }
            Insert::Table { columns, rows } => {
                let mut cells = v_flex().gap_0p5();
                for y in 1..=6 {
                    let mut row = h_flex().gap_0p5();
                    for x in 1..=8 {
                        let selected = x <= *columns && y <= *rows;
                        row = row.child(
                            div()
                                .id(("grid-cell", y * 10 + x))
                                .size(px(16.))
                                .rounded_sm()
                                .cursor_pointer()
                                .border_1()
                                .border_color(if selected { accent } else { border })
                                .bg(if selected {
                                    accent.opacity(0.25)
                                } else {
                                    surface
                                })
                                .on_hover(cx.listener(move |this, over, _, cx| {
                                    if *over {
                                        this.insert = Some(Insert::Table {
                                            columns: x,
                                            rows: y,
                                        });
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.insert = Some(Insert::Table {
                                        columns: x,
                                        rows: y,
                                    });
                                    this.apply_insert(window, cx);
                                })),
                        );
                    }
                    cells = cells.child(row);
                }
                panel = panel.child(
                    h_flex().gap_3().child(cells).child(
                        v_flex()
                            .child(Label::new(format!("{columns} columns × {rows} rows")))
                            .child(
                                Label::new("Includes a header row")
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            ),
                    ),
                );
            }
        }
        panel
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("cancel-insert", "Cancel").on_click(
                        cx.listener(|this, _, window, cx| this.cancel_insert(window, cx)),
                    ))
                    .child(
                        Button::new(
                            "apply-insert",
                            if matches!(insert, Insert::Link { .. }) {
                                "Apply link"
                            } else {
                                "Insert table"
                            },
                        )
                        .style(ButtonStyle::Filled)
                        .on_click(cx.listener(|this, _, window, cx| this.apply_insert(window, cx))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn format_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(insert) = &self.insert {
            return self.picker(insert, cx);
        }
        let colors = cx.theme().colors();
        let (ink, border, accent, surface) = (
            colors.text,
            colors.border_variant,
            colors.text_accent,
            colors.elevated_surface_background,
        );
        let runs = brief_format::styled_runs(&self.last_text);
        let list = self
            .last_text
            .get(..self.selection.start)
            .and_then(|text| text.rsplit('\n').next())
            .and_then(brief_format::list_prefix)
            .map(|prefix| prefix.kind);
        let divider = || div().w_px().h_4().bg(border);
        let control = |id: &'static str, name: &'static str, active: bool| {
            ui::ButtonLike::new(id)
                .size(ButtonSize::None)
                .width(px(30.))
                .height(px(30.).into())
                .tab_index(0_isize)
                .cursor_style(gpui::CursorStyle::PointingHand)
                .toggle_state(active)
                .aria_label(name)
                .tooltip(Tooltip::text(name))
        };
        let mut bar = h_flex()
            .w_full()
            .max_w(px(472.))
            .justify_between()
            .px_1()
            .py_1()
            .bg(surface)
            .rounded_lg()
            .border_1()
            .border_color(border);
        for (id, letter, name, mark) in [
            ("format-bold", "B", "Bold  ⌘B", Mark::Bold),
            ("format-italic", "I", "Italic  ⌘I", Mark::Italic),
            ("format-underline", "U", "Underline  ⌘U", Mark::Underline),
        ] {
            let active = runs.iter().any(|run| {
                run.mark == mark
                    && run.inner.start <= self.selection.start
                    && self.selection.end <= run.inner.end
            });
            bar = bar.child(
                control(id, name, active)
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .font_family(if self.brief.is_some() {
                                "Google Sans"
                            } else {
                                "Helvetica Neue"
                            })
                            .text_color(if active { accent } else { ink })
                            .text_size(px(15.))
                            .map(|text| match mark {
                                Mark::Bold => text.font_weight(gpui::FontWeight::BOLD),
                                Mark::Italic => text.italic(),
                                Mark::Underline => text.underline(),
                                Mark::Color(_) => text,
                            })
                            .child(letter),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.toggle_mark(mark, window, cx)),
                    ),
            );
        }
        if !self.selection.is_empty() {
            bar = bar.child(
                control("format-ink", "Text color", false)
                    .child(
                        div()
                            .text_color(ink)
                            .border_b_2()
                            .border_color(gpui::rgb(0x7c86d6))
                            .child("A"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.insert = Some(Insert::Color);
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(divider());
        for (id, icon, name, kind) in [
            (
                "format-bullets",
                IconName::ListTree,
                "Bulleted list  ⌘⇧8 · Indent ⇥ · Outdent ⇧⇥",
                List::Bullet,
            ),
            (
                "format-checklist",
                IconName::ListTodo,
                "Checklist  ⌘⇧L · Indent ⇥ · Outdent ⇧⇥",
                List::Task,
            ),
            (
                "format-numbers",
                IconName::Hash,
                "Numbered list  ⌘⇧7",
                List::Numbered,
            ),
        ] {
            bar = bar.child(
                control(id, name, list == Some(kind))
                    .child(
                        Icon::new(icon)
                            .size(IconSize::Small)
                            .color(if list == Some(kind) {
                                Color::Accent
                            } else {
                                Color::Default
                            }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_list(kind, cx);
                        window.focus(&this.editor.focus_handle(cx), cx);
                    })),
            );
        }
        bar = bar
            .child(divider())
            .child(
                control("format-link", "Insert or edit link  ⌘K", false)
                    .child(Icon::new(IconName::Link).size(IconSize::Small))
                    .on_click(cx.listener(|this, _, window, cx| this.insert_link(window, cx))),
            )
            .when(self.brief.is_some(), |bar| {
                bar.child(
                    control(
                        "format-image",
                        "Add screenshot · Paste or drop an image",
                        false,
                    )
                    .child(Icon::new(IconName::Image).size(IconSize::Small))
                    .on_click(
                        cx.listener(|this, _, window, cx| brief_images::choose(this, window, cx)),
                    ),
                )
            })
            .child(
                control("format-table", "Insert table  ⌘⇧T", false)
                    .child(Icon::new(IconName::Table).size(IconSize::Small))
                    .on_click(cx.listener(|this, _, _, cx| this.open_table(cx))),
            )
            .child(
                control("format-canvas", "Insert canvas  ⌘⇧D", false)
                    .child(Icon::new(IconName::BrainzCanvas).size(IconSize::Small))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.insert_block(brief_canvas::EMPTY, window, cx)
                    })),
            );
        h_flex()
            .id("brief-tools")
            .flex_none()
            .w_full()
            .overflow_x_scroll()
            .justify_center()
            .px_2()
            .py_2()
            .child(bar)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_creates_valid_markdown_and_rejects_unsafe_links() {
        for columns in 1..=8 {
            for rows in 1..=6 {
                let tables = brief_format::tables(&grid(columns, rows));
                assert!(tables.first().is_some_and(
                    |table| table.header.len() == columns && table.rows.len() + 1 == rows
                ));
            }
        }
        assert!(
            !web_url("javascript:void(0)")
                && !web_url("https://foo bar")
                && web_url("https://example.org/test")
        );
    }
}
