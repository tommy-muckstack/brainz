//! The post-screenshot preview: a small card in the bottom-left corner. Click
//! it to edit it. Hovering holds it open; left alone it goes away.
use super::*;

const PREVIEW_SIZE: Size<Pixels> = Size {
    width: px(232.),
    height: px(176.),
};
const PREVIEW_MARGIN: Pixels = px(20.);
/// How long a fresh preview stays, and how long after the pointer leaves it.
const SHOW_FOR: Duration = Duration::from_secs(8);
const LINGER: Duration = Duration::from_secs(4);

/// Opens a screenshot in Brainz's own editor: arrows, boxes, text,
/// counters, pen, hide, crop, copy text and backdrops. Falls back to Preview
/// if the editor can't start.
pub(crate) fn edit_screenshot(path: &Path, cx: &mut App) {
    open_editor("edit", path, cx);
}

/// Opens a screen recording in Brainz's video editor: trim, background and
/// click zooms. Falls back to the default player if the editor can't start.
pub(crate) fn edit_video(path: &Path, cx: &mut App) {
    open_editor("edit-video", path, cx);
}

/// Pins a screenshot on top of every window, to work from while it's
/// visible. Drag to move, scroll to resize, double-click to edit, Esc closes.
pub(crate) fn pin_screenshot(path: &Path, cx: &mut App) {
    open_editor("pin", path, cx);
}

fn open_editor(command: &'static str, path: &Path, cx: &mut App) {
    let path = path.to_path_buf();
    cx.background_spawn(async move {
        let helper = std::env::current_exe().map(|exe| exe.with_file_name("brainz-capture"));
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        let started = helper.and_then(|helper| {
            std::process::Command::new(helper)
                .arg(command)
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .spawn()
        });
        if let Err(error) = started {
            log::error!("Couldn't start the {command} editor: {error}");
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let mut fallback = std::process::Command::new("/usr/bin/open");
            if command == "edit" {
                fallback.args(["-a", "Preview"]);
            }
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let opened = fallback.arg(&path).status();
            if !opened.is_ok_and(|status| status.success()) {
                log::error!("Couldn't open {}", path.display());
            }
        }
    })
    .detach();
}

const SHUTTER: &[u8] = include_bytes!("../../../../assets/sounds/screenshot.wav");

/// Like MyMan: a bloop, the image on the clipboard, then the preview.
/// The capture helper has already put the screenshot on the clipboard.
pub(super) fn captured(file: PathBuf, cx: &mut App) {
    cx.background_spawn(play_shutter()).detach();
    show(file, cx);
}

async fn play_shutter() {
    let path = paths::data_dir().join("sounds").join("screenshot.wav");
    if !path.is_file() {
        let written = std::fs::create_dir_all(path.parent().unwrap_or(&path))
            .and_then(|_| std::fs::write(&path, SHUTTER));
        if written.log_err().is_none() {
            return;
        }
    }
    smol::process::Command::new("/usr/bin/afplay")
        .arg(&path)
        .status()
        .await
        .log_err();
}

/// A saved screen recording: the helper has put the file on the clipboard
/// and left a poster frame beside it.
pub(super) fn video_saved(movie: PathBuf, cx: &mut App) {
    open_preview(movie, true, cx);
}

pub(super) fn show(file: PathBuf, cx: &mut App) {
    open_preview(file, false, cx);
}

fn open_preview(file: PathBuf, video: bool, cx: &mut App) {
    for window in cx.windows() {
        if let Some(preview) = window.downcast::<ScreenshotPreview>() {
            preview
                .update(cx, |_, window, _| window.remove_window())
                .log_err();
        }
    }
    let Some(display) = cx.primary_display() else {
        return;
    };
    let visible = display.visible_bounds();
    let bounds = Bounds {
        origin: point(
            visible.origin.x + PREVIEW_MARGIN,
            visible.origin.y + visible.size.height - PREVIEW_SIZE.height - PREVIEW_MARGIN,
        ),
        size: PREVIEW_SIZE,
    };
    let poster = if video {
        super::video_poster(&file)
    } else {
        Some(file.clone())
    };
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                let mut preview = ScreenshotPreview {
                    file,
                    poster,
                    copied: false,
                    transcript_status: None,
                    video,
                    hovered: false,
                    generation: 0,
                };
                preview.dismiss_after(SHOW_FOR, window, cx);
                preview
            })
        },
    )
    .log_err();
}

pub(super) struct ScreenshotPreview {
    file: PathBuf,
    poster: Option<PathBuf>,
    video: bool,
    hovered: bool,
    copied: bool,
    transcript_status: Option<&'static str>,
    generation: usize,
}

impl ScreenshotPreview {
    fn dismiss_after(&mut self, delay: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update_in(cx, |this, window, _| {
                if this.generation == generation && !this.hovered {
                    window.remove_window();
                }
            })
            .log_err();
        })
        .detach();
    }

    fn show_transcript_status(&mut self, status: &'static str, cx: &mut Context<Self>) {
        self.transcript_status = Some(status);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            this.update(cx, |this, cx| {
                if this.transcript_status == Some(status) {
                    this.transcript_status = None;
                    cx.notify();
                }
            })
            .log_err();
        })
        .detach();
    }

    fn copy_transcript(&mut self, cx: &mut Context<Self>) {
        let movie = self.file.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { super::video_transcript(&movie) })
                .await;
            this.update(cx, |this, cx| {
                let status = match result {
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        "Text copied"
                    }
                    Err(_) => "Text unavailable",
                };
                this.show_transcript_status(status, cx);
            })
            .log_err();
        })
        .detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.video {
            let movie = self.file.clone();
            cx.spawn(async move |this, cx| {
                let copied = smol::process::Command::new("/usr/bin/osascript")
                    .arg("-e")
                    .arg("on run argv\nset the clipboard to (POSIX file (item 1 of argv))\nend run")
                    .arg(&movie)
                    .status()
                    .await;
                this.update(cx, |this, cx| {
                    let message = if copied.is_ok_and(|status| status.success()) {
                        "Video copied"
                    } else {
                        "Copy failed"
                    };
                    this.show_transcript_status(message, cx);
                })
                .log_err();
            })
            .detach();
            return;
        }
        let file = self.file.clone();
        cx.spawn(async move |this, cx| {
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let bytes = cx
                .background_spawn(async move { std::fs::read(&file) })
                .await;
            this.update(cx, |this, cx| {
                if let Ok(bytes) = bytes {
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                        ImageFormat::Png,
                        bytes,
                    )));
                    this.copied = true;
                    cx.notify();
                }
            })
            .log_err();
        })
        .detach();
    }
}

impl Render for ScreenshotPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let file = self.file.clone();
        let video = self.video;
        let reveal = file.clone();
        v_flex()
            .id("brainz-screenshot-preview")
            .size_full()
            .p_1p5()
            .gap_1()
            .rounded_xl()
            .border_1()
            .border_color(colors.border)
            .bg(colors.elevated_surface_background)
            .shadow_lg()
            .font_ui(cx)
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                this.hovered = *hovered;
                if !*hovered {
                    this.dismiss_after(LINGER, window, cx);
                }
            }))
            .child(
                div()
                    .id("brainz-screenshot-preview-image")
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(colors.element_background)
                    .cursor_pointer()
                    .relative()
                    .when_some(self.poster.clone(), |view, poster| {
                        view.child(img(poster).size_full().object_fit(ObjectFit::Contain))
                    })
                    .when(video, |image| {
                        image.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .size_8()
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(gpui::black().opacity(0.55))
                                        .child(
                                            Icon::new(IconName::PlayFilled)
                                                .size(IconSize::Small)
                                                .color(Color::Custom(gpui::white())),
                                        ),
                                ),
                        )
                    })
                    .on_click(cx.listener(move |_, _, window, cx| {
                        if video {
                            edit_video(&file, cx);
                        } else {
                            edit_screenshot(&file, cx);
                        }
                        window.remove_window();
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_0p5()
                    .pl_1()
                    .when_else(
                        video,
                        |row| {
                            row.child(
                                Button::new(
                                    "preview-transcript",
                                    self.transcript_status.unwrap_or("Copy transcript"),
                                )
                                .aria_label("Copy transcript")
                                .size(ButtonSize::Compact)
                                .label_size(LabelSize::XSmall)
                                .on_click(cx.listener(|this, _, _, cx| this.copy_transcript(cx))),
                            )
                        },
                        |row| {
                            row.child(
                                Label::new(if self.copied {
                                    "Copied"
                                } else {
                                    "Click to edit"
                                })
                                .size(LabelSize::XSmall)
                                .color(if self.copied {
                                    Color::Success
                                } else {
                                    Color::Muted
                                }),
                            )
                        },
                    )
                    .child(div().flex_1())
                    .when(!video, |row| {
                        let pinned = self.file.clone();
                        row.child(
                            IconButton::new("brainz-preview-pin", IconName::Pin)
                                .icon_size(IconSize::XSmall)
                                .aria_label("Pin screenshot on top of your windows")
                                .on_click(move |_, window, cx| {
                                    pin_screenshot(&pinned, cx);
                                    window.remove_window();
                                }),
                        )
                    })
                    .child(
                        IconButton::new("brainz-preview-copy", IconName::Copy)
                            .icon_size(IconSize::XSmall)
                            .aria_label(if video {
                                "Copy video"
                            } else {
                                "Copy screenshot"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                    )
                    .child(
                        IconButton::new("brainz-preview-reveal", IconName::FolderOpen)
                            .icon_size(IconSize::XSmall)
                            .aria_label("Show in Finder")
                            .on_click(move |_, _, cx| crate::reveal_in_finder(&reveal, cx)),
                    )
                    .child(
                        IconButton::new("brainz-preview-close", IconName::Close)
                            .icon_size(IconSize::XSmall)
                            .aria_label("Dismiss preview")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
    }
}
