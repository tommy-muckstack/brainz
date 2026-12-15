use super::*;
use crate::dot_work::{Status, Work};
use uuid::Uuid;

pub(super) struct ResultNote {
    root: PathBuf,
    id: Uuid,
    title: String,
    project: String,
    face: worker_faces::Face,
    original: String,
    editor: Entity<Editor>,
    source: Entity<Editor>,
    viewing_original: bool,
    temporary_until: Option<DateTime<chrono::Utc>>,
    local: bool,
    dirty: bool,
    error: bool,
    copied: bool,
    pending: Option<gpui::Task<()>>,
    _edits: gpui::Subscription,
    _quit: gpui::Subscription,
    _expiry: Option<gpui::Task<()>>,
    _transparent: gpui::Subscription,
}

impl MenuView {
    pub(super) fn open_result(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inbox) = &self.dot_inbox else { return };
        let Some(work) = inbox
            .items
            .iter()
            .find(|work| work.id == id && work.status == Status::Ready)
        else {
            return;
        };
        let local = inbox.mode == DotMode::Codex;
        if !local
            && let Some(url) = work
                .review_url
                .as_deref()
                .and_then(dot_work::external)
                .or_else(|| work.url.as_deref().and_then(dot_work::chatgpt_link))
        {
            cx.open_url(url.as_str());
            return;
        }
        if !self.same_brain(cx)
            || work
                .temporary_until
                .is_some_and(|until| until <= chrono::Utc::now())
        {
            self.error = Some("Result unavailable. Reopen the avatar.".into());
            cx.notify();
            return;
        }
        let root = self.dot_root.clone();
        let work = if local {
            match codex_work::ready_result(&root, id) {
                Ok(work) => work,
                Err(error) => {
                    self.error = Some(error.to_string());
                    cx.notify();
                    return;
                }
            }
        } else {
            work.clone()
        };
        let project = self.project_name(&work);
        let face = cx
            .default_global::<MenuState>()
            .worker_faces
            .result_face(id);
        let display = window.display(cx).map(|display| display.id());
        let bounds = Bounds::centered(display, gpui::size(px(480.), px(540.)), cx);
        let opened = (|| -> Result<()> {
            for handle in cx
                .windows()
                .into_iter()
                .filter_map(|handle| handle.downcast::<ResultNote>())
            {
                let note = handle.read(cx)?;
                if note.root == root && note.id == id {
                    handle.update(cx, |note, window, cx| {
                        // A revision may have finished while this note was open.
                        if let Some(latest) = work.result.as_deref()
                            && note.original != latest
                            && note.save(cx)
                        {
                            let had_edits = note.editor.read(cx).text(cx) != note.original;
                            note.original = latest.to_owned();
                            note.source = note_editor(latest, true, window, cx);
                            if !had_edits {
                                note.editor.update(cx, |editor, cx| {
                                    editor.set_text(latest.to_owned(), window, cx)
                                });
                            }
                            note.viewing_original = had_edits;
                            note.copied = false;
                            cx.notify();
                        }
                        note.focus(window, cx)
                    })?;
                    return Ok(());
                }
            }
            cx.open_window(
                WindowOptions {
                    is_movable: true,
                    ..popup(bounds, true, display)
                },
                move |window, cx| {
                    let view =
                        cx.new(|cx| ResultNote::new(root, work, project, face, local, window, cx));
                    focus_input_panel(view.read(cx).editor.focus_handle(cx), window, cx);
                    view
                },
            )?;
            Ok(())
        })();
        if let Err(error) = opened {
            self.error = Some(format!("Could not open result. {error}"));
            cx.notify();
        }
    }
}

pub(super) fn note_editor(
    text: &str,
    read_only: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Editor> {
    cx.new(|cx| {
        let buffer = cx.new(|cx| language::Buffer::local(text, cx));
        let buffer = cx.new(|cx| editor::MultiBuffer::singleton(buffer, cx));
        let mut editor = Editor::new(editor::EditorMode::full(), buffer, None, window, cx);
        editor.set_read_only(read_only);
        editor.set_show_gutter(false, cx);
        editor.set_show_line_numbers(false, cx);
        editor.set_show_horizontal_scrollbar(false, cx);
        editor.set_show_indent_guides(false, cx);
        editor.set_show_git_diff_gutter(false, cx);
        editor.set_show_code_actions(false, cx);
        editor.set_show_runnables(false, cx);
        editor.set_show_breakpoints(false, cx);
        editor.set_show_wrap_guides(false, cx);
        editor.set_soft_wrap();
        editor.set_text_style_refinement(gpui::TextStyleRefinement {
            font_family: Some("DM Sans".into()),
            font_size: Some(px(16.).into()),
            ..Default::default()
        });
        editor
    })
}

impl ResultNote {
    fn new(
        root: PathBuf,
        work: Work,
        project: String,
        face: worker_faces::Face,
        local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = work.id;
        let original = work.result.unwrap_or(work.milestone);
        let editor = note_editor(
            work.edited_result.as_deref().unwrap_or(&original),
            false,
            window,
            cx,
        );
        let source = note_editor(&original, true, window, cx);
        let edits = cx.subscribe(&editor, |this, _, event: &editor::EditorEvent, cx| {
            if matches!(event, editor::EditorEvent::BufferEdited) {
                this.copied = false;
                if this.local {
                    this.dirty = true;
                    this.pending = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(400))
                            .await;
                        this.update(cx, |note, cx| {
                            note.save(cx);
                            cx.notify();
                        })
                        .log_err();
                    }));
                }
                cx.notify();
            }
        });
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                let saved = this.save(cx);
                cx.notify();
                saved
            })
            .unwrap_or(true)
        });
        let temporary_until = work.temporary_until;
        let expiry = temporary_until.map(|until| {
            let root = root.clone();
            cx.spawn_in(window, async move |_, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if chrono::Utc::now() >= until || !codex_work::result_available(&root, id) {
                        cx.update(|window, _| window.remove_window()).log_err();
                        break;
                    }
                }
            })
        });
        Self {
            root,
            id,
            title: work.title,
            face,
            project,
            original,
            editor,
            source,
            viewing_original: false,
            temporary_until,
            local,
            dirty: false,
            error: false,
            copied: false,
            pending: None,
            _edits: edits,
            _quit: cx.on_app_quit(|this, cx| {
                if !this.save(cx) {
                    log::warn!("Could not save a result note before quitting");
                }
                async {}
            }),
            _expiry: expiry,
            _transparent: keep_transparent(window, cx),
        }
    }

    fn visible(&self) -> &Entity<Editor> {
        if self.viewing_original {
            &self.source
        } else {
            &self.editor
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        focus_input_panel(self.visible().focus_handle(cx), window, cx);
    }

    fn save(&mut self, cx: &App) -> bool {
        if self.dirty {
            self.error = codex_work::save_result_edit(
                &self.root,
                self.id,
                &self.original,
                &self.editor.read(cx).text(cx),
            )
            .is_err();
            self.dirty = self.error;
        }
        !self.error
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.save(cx) {
            window.remove_window();
        } else {
            cx.notify();
        }
    }
}

impl Render for ResultNote {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status = if self.error {
            "Save failed · Copy your edits".to_owned()
        } else if self.viewing_original {
            "Original · Read only".to_owned()
        } else if let Some(until) = self.temporary_until {
            format!(
                "Expires at {}",
                until.with_timezone(&Local).format("%-I:%M %p")
            )
        } else if !self.local {
            "Copy to keep edits".to_owned()
        } else if self.dirty {
            "Saving…".to_owned()
        } else {
            "Saved with task".to_owned()
        };
        v_flex()
            .id("result-note")
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(colors.editor_background)
            .border_1()
            .border_color(colors.border)
            .capture_any_mouse_down(activate_on_press)
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" || (key.modifiers.platform && key.key == "w") {
                    cx.stop_propagation();
                    this.close(window, cx);
                }
            }))
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .bg(colors.elevated_surface_background)
                    .child(
                        h_flex()
                            .id("result-grip")
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.start_window_move()
                            })
                            .child(self.face.portrait(None).render(38.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Label::new(self.project.clone())
                                            .size(LabelSize::Small)
                                            .color(Color::Muted),
                                    )
                                    .child(Label::new(self.title.clone()).truncate()),
                            ),
                    )
                    .child(
                        IconButton::new("close-result", IconName::Close)
                            .aria_label("Close result note")
                            .tab_index(0_isize)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().p_4().child(self.visible().clone()))
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(status)
                                .size(LabelSize::Small)
                                .color(if self.error {
                                    Color::Error
                                } else {
                                    Color::Muted
                                }),
                        ),
                    )
                    .child(
                        Button::new(
                            "compare-result",
                            if self.viewing_original {
                                "My edits"
                            } else {
                                "Original"
                            },
                        )
                        .tab_index(0_isize)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.viewing_original = !this.viewing_original;
                            this.copied = false;
                            window.focus(&this.visible().focus_handle(cx), cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new("copy-result", if self.copied { "Copied" } else { "Copy" })
                            .tab_index(0_isize)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    this.visible().read(cx).text(cx),
                                ));
                                this.copied = true;
                                cx.notify();
                            })),
                    )
                    .when(self.error, |row| {
                        row.child(
                            Button::new("discard-result-edits", "Discard")
                                .tab_index(0_isize)
                                .on_click(|_, window, _| window.remove_window()),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn typing_into_a_result_keeps_the_original_intact(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Review brief","status":"ready","result":"Original brief",
            "milestone":"Finished","updated_at":chrono::Utc::now()
        }))
        .expect("fixture");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                false,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(480.), px(540.)));
        note.update_in(cx, |note, window, cx| note.focus(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("m y space");
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "my Original brief");
            assert_eq!(note.source.read(cx).text(cx), "Original brief");
            assert!(!note.dirty);
        });
    }
}

pub(super) struct ActivityView {
    root: PathBuf,
    editor: Entity<Editor>,
    confirm: bool,
    _transparent: gpui::Subscription,
}

impl MenuView {
    pub(super) fn open_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.dot_root.clone();
        let display = window.display(cx).map(|d| d.id());
        let bounds = Bounds::centered(display, gpui::size(px(540.), px(560.)), cx);
        for handle in cx
            .windows()
            .into_iter()
            .filter_map(|handle| handle.downcast::<ActivityView>())
        {
            if handle.read(cx).is_ok_and(|view| view.root == root)
                && handle
                    .update(cx, |view, window, cx| {
                        view.refresh(false, window, cx);
                        focus_input_panel(view.editor.focus_handle(cx), window, cx);
                    })
                    .is_ok()
            {
                return;
            }
        }
        if cx
            .open_window(
                WindowOptions {
                    is_movable: true,
                    ..popup(bounds, true, display)
                },
                move |window, cx| {
                    let view = cx.new(|cx| {
                        let text = crate::activity::read(&root)
                            .unwrap_or_else(|_| "Couldn’t load activity.".into());
                        ActivityView {
                            root,
                            editor: note_editor(&text, true, window, cx),
                            confirm: false,
                            _transparent: keep_transparent(window, cx),
                        }
                    });
                    focus_input_panel(view.read(cx).editor.focus_handle(cx), window, cx);
                    view
                },
            )
            .is_err()
        {
            self.error = Some("Couldn’t open local activity.".into());
            cx.notify();
        }
    }
}

impl ActivityView {
    fn refresh(&mut self, clear: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = if clear && crate::activity::clear(&self.root).is_err() {
            "Couldn’t clear activity.".into()
        } else {
            crate::activity::read(&self.root).unwrap_or_else(|_| "Couldn’t load activity.".into())
        };
        self.editor = note_editor(&text, true, window, cx);
        self.confirm = false;
        cx.notify();
    }
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        v_flex()
            .id("local-activity")
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(colors.editor_background)
            .border_1()
            .border_color(colors.border)
            .capture_any_mouse_down(activate_on_press)
            .capture_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" || (key.modifiers.platform && key.key == "w") {
                    cx.stop_propagation();
                    window.remove_window();
                }
            }))
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(div().flex_1().child(Label::new(if self.confirm {
                        "Clear this Brain’s activity?"
                    } else {
                        "Activity  ·  On this Mac"
                    })))
                    .child(
                        Button::new("refresh", if self.confirm { "Cancel" } else { "Refresh" })
                            .tab_index(0_isize)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.refresh(false, window, cx)),
                            ),
                    )
                    .child(
                        Button::new(
                            "clear",
                            if self.confirm {
                                "Confirm clear"
                            } else {
                                "Clear…"
                            },
                        )
                        .tab_index(0_isize)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.confirm {
                                this.refresh(true, window, cx)
                            } else {
                                this.confirm = true;
                                cx.notify()
                            }
                        })),
                    )
                    .child(
                        IconButton::new("close", IconName::Close)
                            .tab_index(0_isize)
                            .aria_label("Close activity")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(div().flex_1().min_h_0().p_3().child(self.editor.clone()))
            .child(
                h_flex().p_3().child(
                    Label::new("Latest 500 events · Questions and tasks only · No answers")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
            )
    }
}
