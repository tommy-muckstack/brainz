//! The post-screenshot preview: a small card in the bottom-left corner. Click
//! it to edit in Preview. Hovering holds it open; left alone it goes away.
use super::*;

const PREVIEW_SIZE: Size<Pixels> = Size {
    width: px(232.),
    height: px(176.),
};
const PREVIEW_MARGIN: Pixels = px(20.);
/// How long a fresh preview stays, and how long after the pointer leaves it.
const SHOW_FOR: Duration = Duration::from_secs(8);
const LINGER: Duration = Duration::from_secs(4);

/// Opens a screenshot in Preview, which has Markup for editing.
pub(crate) fn edit_screenshot(path: &Path, cx: &mut App) {
    let path = path.to_path_buf();
    cx.background_spawn(async move {
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        let opened = std::process::Command::new("/usr/bin/open")
            .args(["-a", "Preview"])
            .arg(&path)
            .status();
        if !opened.is_ok_and(|status| status.success()) {
            log::error!("Couldn't open {} in Preview", path.display());
        }
    })
    .detach();
}

const SHUTTER: &[u8] = include_bytes!("../../../../assets/sounds/screenshot.wav");

/// Like MyMan: a bloop, the image on the clipboard, then the preview.
pub(super) fn captured(file: PathBuf, cx: &mut App) {
    cx.background_spawn(play_shutter()).detach();
    cx.spawn(async move |cx| {
        let image = cx
            .background_spawn({
                let file = file.clone();
                async move { std::fs::read(&file) }
            })
            .await;
        cx.update(|cx| {
            match image {
                Ok(image) => cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                    ImageFormat::Png,
                    image,
                ))),
                Err(error) => log::error!("Couldn't copy the screenshot: {error}"),
            }
            show(file, cx);
        });
    })
    .detach();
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

pub(super) fn show(file: PathBuf, cx: &mut App) {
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
                    hovered: false,
                    copied: false,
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
    hovered: bool,
    copied: bool,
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

    fn copy(&mut self, cx: &mut Context<Self>) {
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
                    .child(img(file.clone()).size_full().object_fit(ObjectFit::Contain))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        edit_screenshot(&file, cx);
                        window.remove_window();
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_0p5()
                    .pl_1()
                    .child(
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
                    .child(div().flex_1())
                    .child(
                        IconButton::new("brainz-preview-copy", IconName::Copy)
                            .icon_size(IconSize::XSmall)
                            .aria_label("Copy screenshot")
                            .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                    )
                    .child(
                        IconButton::new("brainz-preview-reveal", IconName::FolderOpen)
                            .icon_size(IconSize::XSmall)
                            .aria_label("Show in Finder")
                            .on_click({
                                let file = self.file.clone();
                                move |_, _, cx| crate::reveal_in_finder(&file, cx)
                            }),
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
