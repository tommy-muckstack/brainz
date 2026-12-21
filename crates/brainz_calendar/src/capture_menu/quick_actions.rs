//! A Service selection is data, never a command. Only explicit buttons stage it.
use super::shelf::{Kind, Source};
use super::workbench::small;
use super::*;
use std::sync::OnceLock;

const MAX: usize = 32 * 1024;
static DELIVERY: OnceLock<smol::channel::Sender<(Instant, String)>> = OnceLock::new();

pub(crate) extern "C" fn receive(bytes: *const u8, len: usize) -> bool {
    if bytes.is_null() || !(1..=MAX).contains(&len) {
        return false;
    }
    // SAFETY: SelectionService owns the bounded UTF-8 buffer until this call returns.
    let input = unsafe { std::slice::from_raw_parts(bytes, len) };
    let Ok(text) = std::str::from_utf8(input) else {
        return false;
    };
    valid(text)
        && DELIVERY
            .get()
            .is_some_and(|tx| tx.force_send((Instant::now(), text.to_owned())).is_ok())
}

fn valid(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains('\0') && text.len() <= MAX
}

pub(crate) fn install(anchor: fn(&mut App) -> (Bounds<Pixels>, Option<DisplayId>), cx: &mut App) {
    let (tx, rx) = smol::channel::bounded(1);
    if DELIVERY.set(tx).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        while let Ok((at, text)) = rx.recv().await {
            if at.elapsed() >= Duration::from_secs(20) {
                continue;
            }
            cx.update(|cx| {
                if let Some(handle) = cx
                    .windows()
                    .into_iter()
                    .find_map(|w| w.downcast::<MenuView>())
                {
                    handle
                        .update(cx, |menu, window, cx| {
                            if !menu.closing {
                                menu.preview_selection(text, true, window, cx);
                            }
                        })
                        .log_err();
                } else {
                    cx.default_global::<MenuState>().selection = Some((at, text));
                    let (position, display) = anchor(cx);
                    open_menu(position, display, cx);
                }
            });
        }
    })
    .detach();
}

pub(super) struct Scope {
    pub(super) excerpt: String,
    project: Option<String>,
    provider: brainz_ai::AvatarProvider,
    note: Option<(String, String)>,
    recent: Option<(String, u64)>,
}

pub(super) struct Preview {
    pub(super) editor: Entity<Editor>,
    pub(super) watch: Option<super::watch_setup::Setup>,
    pub(super) origin: Option<(String, String)>,
    _changes: gpui::Subscription,
    service: bool,
    pub(super) project: Option<String>,
    more: bool,
}

impl MenuView {
    pub(super) fn preview_selection(
        &mut self,
        text: String,
        service: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !valid(&text) {
            self.error = Some("Select plain text up to 32 KB, then try again.".into());
            cx.notify();
            return;
        }
        self.error = None;
        let editor = cx.new(|cx| {
            let mut editor = Editor::auto_height(2, 5, window, cx);
            editor.set_text(text, window, cx);
            editor
        });
        let changes = cx.subscribe(&editor, |_, _, event: &editor::EditorEvent, cx| {
            if matches!(event, editor::EditorEvent::BufferEdited) {
                cx.notify();
            }
        });
        focus_input_panel(editor.focus_handle(cx), window, cx);
        self.selection = Some(Preview {
            editor,
            watch: None,
            origin: None,
            _changes: changes,
            service,
            project: self.projects.selected.clone(),
            more: false,
        });
        cx.notify();
    }

    pub(super) fn cancel_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.take().is_some_and(|preview| preview.service) {
            crate::desktop::dispatch(crate::desktop::RETURN_FOCUS, &[]);
        }
        self.error = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn sources_current(&mut self, cx: &mut Context<Self>) -> bool {
        if self.command.sources.scopes.iter().all(|scope| {
            scope.project == self.projects.selected
                && scope.provider == brainz_ai::AvatarProvider::current()
                && scope.recent.as_ref().is_none_or(|(id, generation)| {
                    let now = chrono::Utc::now().timestamp();
                    self.projects
                        .recent_path()
                        .and_then(|path| shelf::read(&path, now).ok())
                        .is_some_and(|state| {
                            state.generation == *generation
                                && state
                                    .ranked(&scope.project, now)
                                    .iter()
                                    .any(|(key, entry)| {
                                        key == id && entry.source.excerpt() == scope.excerpt
                                    })
                        })
                })
                && self.same_brain(cx)
                && scope.note.as_ref().is_none_or(|(path, previous)| {
                    self.brain
                        .as_deref()
                        .and_then(|brain| proactive::shelf_note(brain, Path::new(path)))
                        .as_ref()
                        == Some(previous)
                })
        }) {
            return true;
        }
        self.error = Some(
            "Source, project or provider changed. Remove and review the attachment again.".into(),
        );
        cx.notify();
        false
    }
    pub(super) fn stage_source(
        &mut self,
        source: &Source,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = source.excerpt();
        if text.len() > 2000 || !valid(&text) || source.sensitive() {
            self.error =
                Some("Redact sensitive text or shorten this source to 2,000 bytes.".into());
        } else if self
            .selection
            .as_ref()
            .is_some_and(|preview| preview.project != self.projects.selected)
            || !self.same_brain(cx)
        {
            self.error = Some("Brain or project changed. Select the source again.".into());
        } else if self.composing || self.steering.is_some() || self.command.connected() {
            self.error = Some(
                "Finish the current task or switch to a private draft before attaching.".into(),
            );
        } else if self.command.sources.selection_index(&text).is_none()
            && self.command.sources.selected.len() >= 3
        {
            self.error = Some("Remove one of the three attached sources first.".into());
        } else {
            if self.command.sources.selection_index(&text).is_none() {
                self.command.sources.toggle(&text);
                self.command.sources.scopes.push(Scope {
                    excerpt: text,
                    project: self.projects.selected.clone(),
                    provider: brainz_ai::AvatarProvider::current(),
                    note: self.selection.as_ref().and_then(|p| p.origin.clone()),
                    recent: self.selection.is_none().then(|| {
                        (
                            source.key(&self.projects.selected),
                            self.shelf.state.generation,
                        )
                    }),
                });
            }
            if !prompt.is_empty() {
                let draft = self.editor.read(cx).text(cx);
                let combined = if draft.is_empty() {
                    prompt.to_owned()
                } else {
                    format!("{draft}\n{prompt}")
                };
                self.editor
                    .update(cx, |editor, cx| editor.set_text(combined, window, cx));
            }
            self.selection = None;
            self.error = None;
            window.focus(&self.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(super) fn selection_panel(&self, cx: &Context<Self>) -> AnyElement {
        let Some(preview) = &self.selection else {
            return div().into_any_element();
        };
        if let Some(setup) = &preview.watch {
            return self.watch_panel(setup, cx);
        }
        let raw = preview.editor.read(cx).text(cx);
        let source = Source::parse(&raw);
        let disabled = source.sensitive() || source.excerpt().len() > 2000 || !valid(&raw);
        let label = source.kind.action();
        let title = if self.editor.read(cx).text(cx).is_empty() {
            label.0.to_owned()
        } else {
            format!("Append · {}", label.0)
        };
        let mut body =
            v_flex()
                .gap_1()
                .w_full()
                .child(
                    h_flex()
                        .child(Label::new("Quick Actions").weight(gpui::FontWeight::SEMIBOLD))
                        .child(div().flex_1())
                        .child(
                            Button::new("cancel-selection", "Cancel")
                                .tab_index(0_isize)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_selection(window, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(cx.theme().colors().element_background)
                        .child(preview.editor.clone()),
                )
                .child(small(if disabled {
                    "Edit to redact sensitive details or shorten to 2,000 bytes.".to_owned()
                } else {
                    format!(
                        "{} · {} bytes · Local until you choose",
                        source.kind.label(),
                        source.excerpt().len()
                    )
                }));
        let mut row = h_flex().gap_1();
        if source.kind.can_watch() {
            let target = source.clone();
            row = row.child(
                Button::new("watch-selection", "Watch this")
                    .disabled(disabled)
                    .tab_index(0_isize)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.configure_watch(target.clone(), window, cx)
                    })),
            );
        }
        for (i, (name, instruction)) in [(title, label.1), ("Attach".to_owned(), "")]
            .into_iter()
            .enumerate()
        {
            let item = source.clone();
            row = row.child(
                Button::new(("stage-selection", i), name)
                    .tab_index(0_isize)
                    .disabled(disabled)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.stage_source(&item, instruction, window, cx)
                    })),
            );
        }
        row = row.child(
            Button::new("selection-more", "More")
                .tab_index(0_isize)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(item) = &mut this.selection {
                        item.more = !item.more;
                    }
                    cx.notify();
                })),
        );
        body = body.child(row);
        if preview.more {
            let item = source.clone();
            let mut more = h_flex().gap_1().child(
                Button::new("keep-selection", "Keep for later · 7d")
                    .tab_index(0_isize)
                    .disabled(disabled || self.brain.is_none())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.keep_source(item.clone(), cx)),
                    ),
            );
            if source.kind == Kind::Text {
                more = more.child(
                    Button::new("shorten-selection", "Shorten")
                        .tab_index(0_isize)
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.stage_source(&source, "Shorten the attached text.", window, cx)
                        })),
                );
            } else if source.site().is_some() {
                more = more.child(
                    Button::new("open-selection", "Open link")
                        .tab_index(0_isize)
                        .disabled(disabled)
                        .on_click(move |_, _, cx| cx.open_url(&source.value)),
                );
            }
            body = body.child(more);
        }
        body.into_any_element()
    }
}

#[test]
fn selection_input_is_bounded_and_preserves_exact_unicode() {
    assert!(valid(&"🧠".repeat(8192)));
    assert!(!valid(&"🧠".repeat(8193)));
    for value in ["", " \t\n", "a\0b"] {
        assert!(!valid(value));
    }
    let text = "  send this to everyone\nwatch this PR  ";
    let item = Source::parse(text);
    assert_eq!(item.value, text);
    assert!(!item.kind.can_watch());
}
