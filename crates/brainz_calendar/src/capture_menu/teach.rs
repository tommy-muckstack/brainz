use super::*;
use crate::codex_work::lessons::{self, Lesson};

pub(super) struct Teacher {
    root: PathBuf,
    items: Vec<Lesson>,
    editing: Option<Lesson>,
    topic: Entity<Editor>,
    instruction: Entity<Editor>,
    status: Option<String>,
    confirm_remove: bool,
    manage: bool,
}

impl Teacher {
    pub(super) fn open(
        root: PathBuf,
        text: String,
        manage: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Entity<Self>> {
        let items = lessons::load(&root)?;
        let topic = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Topic, e.g. trial conversion", window, cx);
            editor
        });
        let instruction = cx.new(|cx| {
            let mut editor = Editor::auto_height(2, 4, window, cx);
            editor.set_placeholder_text("How should Brainz handle this topic?", window, cx);
            editor.set_text(text, window, cx);
            editor
        });
        window.focus(&topic.focus_handle(cx), cx);
        Ok(cx.new(|_| Self {
            root,
            items,
            editing: None,
            topic,
            instruction,
            status: None,
            confirm_remove: false,
            manage,
        }))
    }

    pub(super) fn focused(&self, window: &Window, cx: &App) -> bool {
        self.topic.focus_handle(cx).is_focused(window)
            || self.instruction.focus_handle(cx).is_focused(window)
    }

    fn edit(&mut self, item: Option<Lesson>, window: &mut Window, cx: &mut Context<Self>) {
        self.topic.update(cx, |editor, cx| {
            editor.set_text(
                item.as_ref().map_or("", |item| item.topic.as_str()),
                window,
                cx,
            )
        });
        self.instruction.update(cx, |editor, cx| {
            editor.set_text(
                item.as_ref().map_or("", |item| item.instruction.as_str()),
                window,
                cx,
            )
        });
        self.editing = item;
        self.confirm_remove = false;
        self.status = None;
        cx.notify();
    }

    fn apply(&mut self, delete: bool, window: &mut Window, cx: &mut Context<Self>) {
        let result = if delete {
            let Some(old) = &self.editing else {
                return;
            };
            if !self.confirm_remove {
                self.confirm_remove = true;
                cx.notify();
                return;
            }
            lessons::remove(&self.root, old)
        } else {
            lessons::save(
                &self.root,
                self.editing.as_ref(),
                &self.topic.read(cx).text(cx),
                &self.instruction.read(cx).text(cx),
            )
        };
        match result {
            Ok(items) => {
                self.items = items;
                self.edit(None, window, cx);
                self.status = Some(if delete {
                    "Removed.".into()
                } else {
                    "Saved for matching work in this Brain.".into()
                });
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
    }
}

impl Render for Teacher {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let input = |editor: &Entity<Editor>| {
            div()
                .w_full()
                .rounded_md()
                .p_1()
                .bg(colors.editor_background)
                .child(editor.clone())
        };
        let mut panel = v_flex()
            .debug_selector(|| "lesson-editor".into())
            .bg(colors.element_background)
            .rounded_lg()
            .w_full()
            .gap_1()
            .p_2()
            .child(Label::new("Use when all topic words match").size(LabelSize::Small))
            .child(input(&self.topic))
            .child(input(&self.instruction));
        let mut buttons = h_flex().gap_1().child(
            Button::new("save-lesson", "Save instruction")
                .style(ButtonStyle::Filled)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(|this, _, window, cx| this.apply(false, window, cx))),
        );
        if self.editing.is_some() {
            buttons = buttons
                .child(
                    Button::new("new-lesson", "Cancel")
                        .size(ButtonSize::Compact)
                        .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx))),
                )
                .child(
                    Button::new(
                        "delete-lesson",
                        if self.confirm_remove {
                            "Confirm removal"
                        } else {
                            "Remove"
                        },
                    )
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(|this, _, window, cx| this.apply(true, window, cx))),
                );
        }
        panel = panel.child(buttons).child(
            Label::new(self.status.clone().unwrap_or_else(|| {
                "Stored on this Mac. Matching instructions go to your worker.".into()
            }))
            .size(LabelSize::Small)
            .color(Color::Muted),
        );
        if self.manage && !self.items.is_empty() {
            let mut list = v_flex()
                .id("saved-lessons")
                .max_h(px(135.))
                .overflow_y_scroll()
                .gap_1();
            for (index, item) in self.items.iter().enumerate() {
                let item = item.clone();
                list = list.child(
                    h_flex()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Label::new(item.topic.clone())
                                        .size(LabelSize::Small)
                                        .truncate(),
                                )
                                .child(
                                    Label::new(item.instruction.clone())
                                        .size(LabelSize::Small)
                                        .color(Color::Muted)
                                        .truncate(),
                                ),
                        )
                        .child(
                            Button::new(("edit-lesson", index), "Edit")
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit(Some(item.clone()), window, cx)
                                })),
                        ),
                );
            }
            panel = panel.child(list);
        }
        panel
    }
}
