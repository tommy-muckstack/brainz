use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{ClipboardEntry, ExternalPaths};
use image::{ImageDecoder as _, ImageReader, codecs::jpeg::JpegEncoder};
use std::io::{Cursor, Read as _};
use std::os::unix::fs::OpenOptionsExt as _;
use uuid::Uuid;

pub(super) const IMAGE_QUESTION: &str = "What do you notice in the attached images?";
const MAX_IMAGES: usize = 4;
const MAX_BYTES: usize = 20 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Photo {
    pub data: Arc<str>,
    pub preview: Arc<Image>,
}

impl Photo {
    pub(super) fn copyable_preview(&self, id: impl Into<gpui::ElementId>) -> AnyElement {
        let photo = self.clone();
        ui::right_click_menu(id)
            .trigger(move |_, _, _| {
                img(photo.preview)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
            })
            .menu(move |window, cx| {
                let data = photo.data.clone();
                ui::ContextMenu::build(window, cx, move |menu, _, _| {
                    menu.entry("Copy Image", None, move |_, cx| {
                        if let Some(bytes) = STANDARD.decode(data.as_bytes()).log_err() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_image(
                                &Image::from_bytes(ImageFormat::Jpeg, bytes),
                            ));
                        }
                    })
                })
            })
            .into_any_element()
    }
}

#[derive(Default)]
pub(super) struct Tray {
    pub items: Vec<Photo>,
    pub files: Vec<(String, String)>,
    pending: Option<Uuid>,
    pub loading: bool,
    error: Option<&'static str>,
}

pub(super) enum Input {
    File(PathBuf),
    Bytes(Vec<u8>),
}

impl Input {
    pub(super) fn decode(self) -> Result<image::DynamicImage> {
        let bytes = match self {
            Self::File(path) => {
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(path)?;
                anyhow::ensure!(file.metadata()?.is_file());
                let mut bytes = Vec::new();
                file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
                bytes
            }
            Self::Bytes(bytes) => bytes,
        };
        anyhow::ensure!(bytes.len() <= MAX_BYTES);
        let format = image::guess_format(&bytes)?;
        anyhow::ensure!(matches!(
            format,
            image::ImageFormat::Jpeg
                | image::ImageFormat::Png
                | image::ImageFormat::WebP
                | image::ImageFormat::Tiff
                | image::ImageFormat::Gif
        ));
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(12000);
        limits.max_image_height = Some(12000);
        limits.max_alloc = Some(160 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let (width, height) = decoder.dimensions();
        anyhow::ensure!(
            width.saturating_mul(height) <= 32_000_000
                && decoder.total_bytes() <= 160 * 1024 * 1024
        );
        let orientation = decoder.orientation()?;
        let mut image = image::DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(image)
    }

    fn prepare(self) -> Result<Photo> {
        let image = self.decode()?;
        let image = if image.width().max(image.height()) > 1920 {
            image.thumbnail(1920, 1920)
        } else {
            image
        };
        // Flatten transparency before JPEG encoding so hidden RGB values stay hidden.
        let mut canvas = image::RgbaImage::from_pixel(
            image.width(),
            image.height(),
            image::Rgba([255, 255, 255, 255]),
        );
        image::imageops::overlay(&mut canvas, &image, 0, 0);
        let rgb = image::DynamicImage::ImageRgba8(canvas).into_rgb8();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 88).encode_image(&rgb)?;
        anyhow::ensure!(jpeg.len() <= 3 * 1024 * 1024);
        let preview = image::DynamicImage::ImageRgb8(rgb).thumbnail(144, 144);
        let mut thumbnail = Vec::new();
        JpegEncoder::new_with_quality(&mut thumbnail, 85).encode_image(&preview)?;
        Ok(Photo {
            data: STANDARD.encode(jpeg).into(),
            preview: Arc::new(Image::from_bytes(ImageFormat::Jpeg, thumbnail)),
        })
    }
}

pub(super) trait Chat: Render + Sized {
    const ARTIFACT: bool = false;
    fn tray(&mut self) -> &mut Tray;
    fn field(&self) -> &Entity<Editor>;
}

impl Chat for MenuView {
    fn tray(&mut self) -> &mut Tray {
        &mut self.images
    }
    fn field(&self) -> &Entity<Editor> {
        &self.editor
    }
}

fn read_attachment(path: &Path) -> Result<(String, String)> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Missing file name")?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    anyhow::ensure!(file.metadata()?.is_file());
    let mut body = String::new();
    file.take(65537).read_to_string(&mut body)?;
    anyhow::ensure!(!body.trim().is_empty() && !body.contains('\0') && body.len() <= 65536);
    Ok((name.to_owned(), body))
}

fn load<V: Chat>(view: &mut V, inputs: Vec<Input>, window: &mut Window, cx: &mut Context<V>) {
    let tray = view.tray();
    if tray.loading || inputs.is_empty() {
        return;
    }
    if inputs.len() + tray.items.len() + tray.files.len() > MAX_IMAGES {
        tray.error = Some("Attach up to four files at a time.");
        cx.notify();
        return;
    }
    tray.error = None;
    tray.loading = true;
    let token = Uuid::new_v4();
    tray.pending = Some(token);
    cx.notify();
    cx.spawn_in(window, async move |view, cx| {
        let result = cx
            .background_spawn(async move {
                let mut images = Vec::new();
                let mut files = Vec::new();
                for input in inputs {
                    if V::ARTIFACT
                        && let Input::File(path) = &input
                        && path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| {
                                matches!(
                                    ext.to_ascii_lowercase().as_str(),
                                    "md" | "markdown" | "txt" | "csv" | "json"
                                )
                            })
                    {
                        files.push(read_attachment(path)?);
                    } else {
                        images.push(input.prepare()?);
                    }
                }
                Ok::<_, anyhow::Error>((images, files))
            })
            .await;
        view.update_in(cx, |view, window, cx| {
            let tray = view.tray();
            if tray.pending != Some(token) {
                return;
            }
            tray.pending = None;
            tray.loading = false;
            match result {
                Ok((items, files)) => {
                    tray.items.extend(items);
                    tray.files.extend(files);
                }
                Err(_) if V::ARTIFACT => {
                    tray.error =
                        Some("Use Markdown, TXT, JSON or CSV up to 64 KB, or an image up to 20 MB.")
                }
                Err(_) => {
                    tray.error = Some("Use PNG, JPEG, WebP, GIF or TIFF up to 20 MB and 32 MP.")
                }
            }
            window.focus(&view.field().focus_handle(cx), cx);
            cx.notify();
        })
        .log_err();
    })
    .detach();
}

pub(super) fn picker<V: Chat>(tray: &Tray, cx: &Context<V>) -> impl IntoElement {
    IconButton::new("attach-chat-images", IconName::Plus)
        .aria_label(if V::ARTIFACT {
            "Attach files"
        } else {
            "Attach images"
        })
        .tooltip(ui::Tooltip::text(if V::ARTIFACT {
            "Attach notes, text files or images · Paste ⌘V or drop files"
        } else {
            "Add images to Quick chat · Paste ⌘V or drop files"
        }))
        .when(V::ARTIFACT, |button| {
            button
                .icon_color(Color::Custom(gpui::rgb(0x52627a).into()))
                .hover_background(gpui::rgb(0xe5ebf7).into())
        })
        .disabled(!tray.can_add())
        .on_click(cx.listener(|view, _, window, cx| choose_images(view, window, cx)))
}

pub(super) fn choose_images<V: Chat>(view: &mut V, window: &mut Window, cx: &mut Context<V>) {
    let tray = view.tray();
    if !tray.can_add() {
        return;
    }
    // Finder can dismiss without delivering a selection. Only block while decoding files.
    let token = Uuid::new_v4();
    tray.pending = Some(token);
    tray.error = None;
    cx.notify();
    let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some(
            if V::ARTIFACT {
                "Attach files"
            } else {
                "Add images"
            }
            .into(),
        ),
    });
    cx.spawn_in(window, async move |view, cx| {
        let selected = selection.await;
        view.update_in(cx, |view, window, cx| {
            if view.tray().pending != Some(token) {
                return;
            }
            view.tray().pending = None;
            match selected {
                Ok(Ok(Some(files))) => load(
                    view,
                    files.into_iter().map(Input::File).collect(),
                    window,
                    cx,
                ),
                Ok(Ok(None)) => {}
                _ => view.tray().error = Some("Couldn’t open the file picker."),
            }
            window.focus(&view.field().focus_handle(cx), cx);
            cx.notify();
        })
        .log_err();
    })
    .detach();
}

pub(super) fn paste<V: Chat>(
    view: &mut V,
    _: &editor::actions::Paste,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let Some(clipboard) = cx.read_from_clipboard() else {
        return;
    };
    let mut inputs = Vec::new();
    for entry in clipboard.into_entries() {
        match entry {
            ClipboardEntry::Image(image) => inputs.push(Input::Bytes(image.bytes)),
            ClipboardEntry::ExternalPaths(paths) => {
                inputs.extend(paths.paths().iter().cloned().map(Input::File))
            }
            ClipboardEntry::String(_) => {}
        }
    }
    if !inputs.is_empty() {
        cx.stop_propagation();
        load(view, inputs, window, cx);
    }
}

#[cfg(target_os = "macos")]
pub(super) fn accept_text(window: &Window) {
    use cocoa::{
        appkit::{NSFilenamesPboardType, NSPasteboardTypeString},
        base::{id, nil},
        foundation::NSArray,
    };
    use objc::{class, msg_send, sel, sel_impl};
    let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window) else {
        return;
    };
    let raw_window_handle::RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: Called on the main thread while the window owns its AppKit view.
    unsafe {
        let view = appkit.ns_view.as_ptr() as id;
        let native: id = msg_send![view, window];
        if native == nil {
            return;
        }
        let url: id = msg_send![class!(NSString), stringWithUTF8String:c"public.url".as_ptr()];
        let types =
            NSArray::arrayWithObjects(nil, &[NSFilenamesPboardType, url, NSPasteboardTypeString]);
        let () = msg_send![native,registerForDraggedTypes:types];
    }
}

pub(super) fn drop_text<V: Chat>(
    view: &mut V,
    text: &gpui::ExternalText,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    cx.stop_propagation();
    view.field().update(cx, |editor, cx| {
        let mut content = editor.text(cx);
        if !content.is_empty() {
            content.push('\n');
        }
        content.push_str(text.0.trim());
        editor.set_text(content, window, cx);
    });
    window.focus(&view.field().focus_handle(cx), cx);
}

pub(super) fn drop_files<V: Chat>(
    view: &mut V,
    paths: &ExternalPaths,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    cx.stop_propagation();
    load(
        view,
        paths.paths().iter().cloned().map(Input::File).collect(),
        window,
        cx,
    );
}

impl Tray {
    pub fn can_add(&self) -> bool {
        !self.loading && self.items.len() + self.files.len() < MAX_IMAGES
    }

    pub fn blocked(&self) -> bool {
        self.loading || self.error.is_some()
    }

    pub fn question(&self, text: &str) -> String {
        if text.trim().is_empty() && !self.files.is_empty() {
            "Summarize the attached files.".into()
        } else if text.trim().is_empty() && !self.items.is_empty() {
            IMAGE_QUESTION.into()
        } else {
            text.trim().to_owned()
        }
    }

    pub fn row<V: Chat>(&self, cx: &Context<V>) -> Option<AnyElement> {
        if self.items.is_empty() && self.files.is_empty() && !self.loading && self.error.is_none() {
            return None;
        }
        let mut row = h_flex().gap_2().flex_wrap();
        for (index, (name, _)) in self.files.iter().enumerate() {
            row = row.child(
                h_flex()
                    .max_w_full()
                    .gap_1()
                    .rounded_md()
                    .px_2()
                    .bg(gpui::rgb(0xe7edf6))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(gpui::rgb(0x263d55))
                            .child(name.clone()),
                    )
                    .child(
                        IconButton::new(("remove-file", index), IconName::Close)
                            .aria_label("Remove file")
                            .icon_color(Color::Custom(gpui::rgb(0x263d55).into()))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let tray = view.tray();
                                if index < tray.files.len() {
                                    tray.files.remove(index);
                                }
                                tray.error = None;
                                window.focus(&view.field().focus_handle(cx), cx);
                                cx.notify();
                            })),
                    ),
            );
        }
        for (index, photo) in self.items.iter().enumerate() {
            row = row.child(
                div()
                    .relative()
                    .size(px(58.))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(cx.theme().colors().editor_background)
                    .child(photo.copyable_preview(("copy-chat-photo", index)))
                    .child(
                        div()
                            .debug_selector(move || format!("chat-remove-{index}"))
                            .absolute()
                            .top_0()
                            .right_0()
                            .rounded_full()
                            .bg(cx.theme().colors().elevated_surface_background)
                            .child(
                                IconButton::new(("remove-chat-image", index), IconName::Close)
                                    .icon_size(IconSize::XSmall)
                                    .aria_label(format!("Remove image {}", index + 1))
                                    .tooltip(ui::Tooltip::text("Remove image"))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        let tray = view.tray();
                                        if index < tray.items.len() {
                                            tray.items.remove(index);
                                        }
                                        tray.error = None;
                                        window.focus(&view.field().focus_handle(cx), cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
        if self.loading {
            row = row.child(
                Label::new("Adding files…")
                    .color(Color::Muted)
                    .size(LabelSize::Small),
            );
        }
        if self.loading {
            row = row.child(
                IconButton::new("cancel-reading", IconName::Close)
                    .aria_label("Cancel loading")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.tray().pending = None;
                        view.tray().loading = false;
                        cx.notify();
                    })),
            );
        }
        if let Some(error) = self.error {
            row = row
                .child(Label::new(error).color(Color::Error).size(LabelSize::Small))
                .child(
                    IconButton::new("clear-image-error", IconName::Close)
                        .aria_label("Dismiss image error")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.tray().error = None;
                            cx.notify();
                        })),
                );
        }
        Some(row.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_files_are_read_as_evidence_and_symlinks_are_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Wrenchy.md");
        std::fs::write(&path, "# Product guide")?;
        assert_eq!(read_attachment(&path)?.1, "# Product guide");
        let link = dir.path().join("alias.md");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(read_attachment(&link).is_err());
        std::fs::write(&path, vec![b'x'; 65537])?;
        assert!(read_attachment(&path).is_err());
        Ok(())
    }

    fn sample() -> Vec<u8> {
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(12, 8)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .expect("encode fixture");
        encoded.into_inner()
    }

    #[test]
    fn selected_files_are_decoded_and_reencoded_without_paths_or_metadata() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("private.png");
        std::fs::write(&file, sample())?;
        let from_file = Input::File(file).prepare()?;
        let clipboard = Input::Bytes(sample()).prepare()?;
        assert_eq!(from_file.data, clipboard.data);
        let jpeg = STANDARD.decode(from_file.data.as_ref())?;
        assert_eq!(image::guess_format(&jpeg)?, image::ImageFormat::Jpeg);
        let decoded = image::load_from_memory(&jpeg)?.into_rgb8();
        assert_eq!(decoded.dimensions(), (12, 8));
        assert!(decoded.pixels().all(|pixel| pixel.0 == [255, 255, 255]));
        assert!(Input::Bytes(b"not a picture".to_vec()).prepare().is_err());
        assert!(Input::File(directory.path().into()).prepare().is_err());
        Ok(())
    }

    #[gpui::test]
    fn avatar_paste_keeps_text_and_limits_images(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_reduce_motion(true);
        });
        let directory = tempfile::tempdir().expect("fixture directory");
        let (menu, cx) = cx.add_window_view(|window, cx| {
            let menu = MenuView::new(
                None,
                vec![],
                vec![],
                vec![],
                directory.path().into(),
                false,
                false,
                window,
                cx,
            );
            focus_input_panel(menu.focus_handle(cx), window, cx);
            menu
        });
        cx.simulate_resize(gpui::size(MENU_WIDTH, MENU_HEIGHT));
        cx.run_until_parked();
        cx.write_to_clipboard(ClipboardItem::new_string("Review this".into()));
        cx.dispatch_action(editor::actions::Paste);
        cx.run_until_parked();
        for _ in 0..=MAX_IMAGES {
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Png,
                sample(),
            )));
            cx.dispatch_action(editor::actions::Paste);
            cx.run_until_parked();
        }
        menu.read_with(cx, |menu, cx| {
            assert_eq!(menu.editor.read(cx).text(cx), "Review this");
            assert_eq!(menu.images.items.len(), MAX_IMAGES);
            assert!(menu.images.error.is_some());
            assert!(!menu.images.question("").is_empty());
        });
        let remove = cx.debug_bounds("chat-remove-1").expect("remove image");
        cx.simulate_click(remove.center(), Default::default());
        cx.run_until_parked();
        menu.read_with(cx, |menu, cx| {
            assert_eq!(menu.images.items.len(), MAX_IMAGES - 1);
            assert!(menu.images.error.is_none());
            assert_eq!(menu.editor.read(cx).text(cx), "Review this");
        });
    }
}
