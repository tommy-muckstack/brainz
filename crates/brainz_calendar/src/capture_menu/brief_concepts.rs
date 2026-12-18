//! Concept previews belong to a single chat turn. Only an explicit selection
//! becomes part of the task, independently of future generations.
use super::*;

impl ResultNote {
    pub(super) fn concepts(
        &self,
        brief: &AgentArtifact,
        key: &str,
        frames: &[Frame],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(task) = brief.parts.iter().find(|p| p.kind() == "Task") else {
            return div().into_any_element();
        };
        if frames.is_empty() {
            return div().into_any_element();
        }
        let document = key == task.key;
        let count = frames.len();
        let index = brief
            .slides
            .get(key)
            .copied()
            .unwrap_or_default()
            .min(count - 1);
        let frame = &frames[index];
        let inserted = task.images.contains(frame);
        let width = if document {
            brief.page_width(window)
        } else if compact(window) {
            f32::from(window.bounds().size.width) - 48.
        } else {
            brief.sidebar_width(window) - 32.
        };
        let (w, h) = wireframe_png::size(std::slice::from_ref(frame));
        let height = (width * h as f32 / w as f32)
            .min(f32::from(window.bounds().size.height) * if document { 0.24 } else { 0.42 });
        let mut controls = h_flex()
            .w_full()
            .gap_1()
            .text_size(px(12.))
            .text_color(rgb(MUTED));
        if count > 1 {
            let step = |to| {
                let key = key.to_owned();
                cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    if let Some(brief) = &mut this.brief {
                        brief.slides.insert(key.clone(), to);
                        cx.notify();
                    }
                })
            };
            controls = controls
                .child(
                    icon("previous", IconName::ChevronLeft, "Previous concept", false)
                        .on_click(step((index + count - 1) % count)),
                )
                .child(format!("{} / {count}", index + 1))
                .child(
                    div().debug_selector(|| "next-concept".into()).child(
                        icon("next", IconName::ChevronRight, "Next concept", false)
                            .on_click(step((index + 1) % count)),
                    ),
                );
        }
        controls = controls.child(div().flex_1());
        if inserted && !document {
            controls = controls.child("In document");
        } else {
            let task_key = task.key.clone();
            let selected = frame.clone();
            controls = controls.child(
                div()
                    .debug_selector(move || {
                        if document {
                            "remove-concept".into()
                        } else {
                            "insert-concept".into()
                        }
                    })
                    .child(
                        Button::new(
                            "place",
                            if document {
                                "Remove"
                            } else {
                                "Insert into document"
                            },
                        )
                        .size(ButtonSize::Compact)
                        .color(ink(if document { MUTED } else { 0x3455ae }))
                        .disabled(brief.revision.is_some())
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                let change = if document {
                                    Change::RemoveImage(selected.clone())
                                } else {
                                    Change::InsertImage(selected.clone())
                                };
                                this.update_part(task_key.clone(), change, window, cx);
                            },
                        )),
                    ),
            );
        }
        v_flex()
            .id(SharedString::from(format!("concepts-{key}")))
            .w_full()
            .min_w_0()
            .flex_none()
            .gap_1()
            .child(self.concept_image(frame, height, false, window, cx))
            .child(controls)
            .into_any_element()
    }

    pub(super) fn expanded_concept(
        &self,
        frame: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let height = (f32::from(window.bounds().size.height) - 104.).max(80.);
        v_flex()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_2()
            .text_color(rgb(INK))
            .child(
                h_flex()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(frame.caption.clone()),
                    )
                    .child(
                        Button::new("close-concept", "Done")
                            .color(ink(0x3455ae))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(brief) = &mut this.brief {
                                    brief.expanded_wireframe = None;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(self.concept_image(frame, height, true, window, cx))
            .into_any_element()
    }

    fn concept_image(
        &self,
        frame: &Frame,
        height: f32,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = "concept-actions";
        let mut picture = div()
            .id("picture")
            .group(group)
            .relative()
            .w_full()
            .flex_none()
            .h(px(height))
            .rounded_lg()
            .border_1()
            .border_color(rgb(RULE))
            .bg(gpui::white())
            .debug_selector(|| "concept-image".into());
        let preview = window.use_asset::<wireframe_png::Sheet>(&vec![frame.clone()], cx);
        if let Some(Some(image)) = preview {
            let toggle = || {
                let frame = frame.clone();
                cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    if let Some(brief) = &mut this.brief {
                        brief.expanded_wireframe = (!expanded).then(|| frame.clone());
                        cx.notify();
                    }
                })
            };
            picture = picture
                .child(
                    div()
                        .id("zoom")
                        .size_full()
                        .cursor_pointer()
                        .on_click(toggle())
                        .child(
                            img(image.clone())
                                .object_fit(ObjectFit::Contain)
                                .size_full(),
                        ),
                )
                .child(
                    h_flex()
                        .absolute()
                        .right_1()
                        .top_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(RULE))
                        .bg(gpui::white())
                        .invisible()
                        .group_hover(group, |el| el.visible())
                        .child(
                            div().debug_selector(|| "expand-wireframe".into()).child(
                                Button::new("expand", if expanded { "Collapse" } else { "Expand" })
                                    .size(ButtonSize::Compact)
                                    .color(ink(INK))
                                    .on_click(toggle()),
                            ),
                        )
                        .child(
                            div().debug_selector(|| "copy-wireframe".into()).child(
                                Button::new("copy", "Copy PNG")
                                    .size(ButtonSize::Compact)
                                    .color(ink(INK))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_image(&image));
                                    }),
                            ),
                        ),
                );
        } else {
            picture = picture
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(MUTED))
                .child(if preview.is_some() {
                    "Wireframe unavailable"
                } else {
                    "Drawing concept…"
                });
        }
        picture.into_any_element()
    }
}
