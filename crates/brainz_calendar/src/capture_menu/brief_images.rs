use super::*;
use chat_images::Input;
use editor::display_map::{BlockPlacement, BlockProperties, BlockStyle};
use gpui::{ClipboardEntry, ExternalPaths, WeakEntity};
use std::{
    fs,
    io::BufWriter,
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
};

const PREFIX: &str = "![Screenshot](brainz-image:";

pub(super) struct Screenshots {
    directory: PathBuf,
    pub(super) message: Option<&'static str>,
    loading: bool,
}

impl Screenshots {
    pub(super) fn new(id: Uuid) -> Self {
        Self {
            directory: paths::data_dir().join("brief-images").join(id.to_string()),
            message: None,
            loading: false,
        }
    }

    pub(super) fn blocks(
        &self,
        text: &str,
        width: f32,
        editor: Option<WeakEntity<Editor>>,
        anchor: impl Fn(usize) -> editor::Anchor,
    ) -> Vec<BlockProperties<editor::Anchor>> {
        let mut blocks = Vec::new();
        for (start, _) in text.match_indices(PREFIX) {
            if start > 0 && !text[..start].ends_with('\n') {
                continue;
            }
            let Some(line) = text[start..].lines().next() else {
                continue;
            };
            let Some((id, aspect)) = reference(line) else {
                continue;
            };
            let path = self.directory.join(format!("{id}.png"));
            let height = (width * aspect).clamp(90., 345.);
            let editor = editor.clone();
            let original = line.to_owned();
            blocks.push(BlockProperties {
                placement: BlockPlacement::Replace(anchor(start)..=anchor(start + line.len() - 1)),
                height: Some((height / 22.).ceil() as u32 + 1),
                style: BlockStyle::Flex,
                priority: 0,
                render: Arc::new(move |_| {
                    let path = path.clone();
                    let original = original.clone();
                    div()
                        .id(("brief-screenshot", start))
                        .group("screenshot")
                        .debug_selector(|| "brief-screenshot".into())
                        .relative()
                        .w_full()
                        .h(px(height))
                        .rounded_lg()
                        .overflow_hidden()
                        .cursor_pointer()
                        .tooltip(ui::Tooltip::text("Show original in Finder"))
                        .child(
                            gpui::img(path.clone())
                                .size_full()
                                .object_fit(gpui::ObjectFit::Contain),
                        )
                        .on_click(move |_, _, cx| cx.reveal_path(&path))
                        .when_some(editor.clone(), |row, editor| {
                            row.child(
                                div()
                                    .absolute()
                                    .top_1()
                                    .right_1()
                                    .rounded_md()
                                    .bg(gpui::white())
                                    .invisible()
                                    .group_hover("screenshot", |s| s.visible())
                                    .child(
                                        IconButton::new(
                                            ("remove-screenshot", start),
                                            IconName::Close,
                                        )
                                        .icon_color(Color::Custom(gpui::rgb(0x52627a).into()))
                                        .tooltip(ui::Tooltip::text("Remove from note"))
                                        .on_click(
                                            move |_, window, cx| {
                                                cx.stop_propagation();
                                                remove(&editor, start, &original, window, cx);
                                            },
                                        ),
                                    ),
                            )
                        })
                        .into_any_element()
                }),
            });
        }
        blocks
    }
}

fn remove(
    editor: &WeakEntity<Editor>,
    start: usize,
    original: &str,
    window: &mut Window,
    cx: &mut App,
) {
    editor
        .update(cx, |editor, cx| {
            let end = start + original.len();
            if !editor.read_only(cx) && editor.text(cx).get(start..end) == Some(original) {
                editor.transact(window, cx, |editor, _, cx| {
                    editor.edit([(MultiBufferOffset(start)..MultiBufferOffset(end), "")], cx);
                });
            }
        })
        .log_err();
}

// Resolve only opaque identifiers from this brief, never a path from Markdown.
fn reference(line: &str) -> Option<(Uuid, f32)> {
    let (id, size) = line
        .strip_prefix(PREFIX)?
        .strip_suffix("\")")?
        .split_once(" \"")?;
    let (width, height) = size.split_once('x')?;
    let (width, height) = (width.parse::<u32>().ok()?, height.parse::<u32>().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some((Uuid::parse_str(id).ok()?, height as f32 / width as f32))
}

fn store(directory: &Path, input: Input) -> anyhow::Result<String> {
    let image = input.decode()?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(directory)?;
    let id = Uuid::new_v4();
    let path = directory.join(format!("{id}.png"));
    let mut output = BufWriter::new(
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW_ANY)
            .open(path)?,
    );
    image.write_to(&mut output, image::ImageFormat::Png)?;
    output.flush()?;
    Ok(format!(
        "{PREFIX}{id} \"{}x{}\")",
        image.width(),
        image.height()
    ))
}

fn insert(
    view: &mut ResultNote,
    inputs: Vec<Input>,
    window: &mut Window,
    cx: &mut Context<ResultNote>,
) {
    if inputs.is_empty()
        || view.screenshots.loading
        || view.viewing_original
        || view.editor.read(cx).read_only(cx)
    {
        return;
    }
    if inputs.len() > 4 {
        view.screenshots.message = Some("Add up to four screenshots at a time.");
        cx.notify();
        return;
    }
    let directory = view.screenshots.directory.clone();
    let editor = view.editor.clone();
    view.screenshots.loading = true;
    view.screenshots.message = Some("Adding screenshots…");
    cx.notify();
    cx.spawn_in(window, async move |view, cx| {
        let result = cx
            .background_spawn(async move {
                inputs
                    .into_iter()
                    .map(|input| store(&directory, input))
                    .collect::<anyhow::Result<Vec<_>>>()
            })
            .await;
        view.update_in(cx, |view, window, cx| {
            view.screenshots.loading = false;
            view.screenshots.message = None;
            match result.log_err() {
                Some(lines) if editor == view.editor && !view.editor.read(cx).read_only(cx) => {
                    view.insert_block(&lines.join("\n\n"), window, cx);
                }
                Some(_) => {
                    view.screenshots.message = Some("Note changed. Add the screenshot again.")
                }
                None => {
                    view.screenshots.message =
                        Some("Couldn’t add screenshot. Try a PNG or JPEG up to 20 MB and 32 MP.")
                }
            }
            cx.notify();
        })
        .log_err();
    })
    .detach();
}

pub(super) fn paste(
    view: &mut ResultNote,
    _: &editor::actions::Paste,
    window: &mut Window,
    cx: &mut Context<ResultNote>,
) {
    let Some(item) = cx.read_from_clipboard() else {
        return;
    };
    let mut inputs = Vec::new();
    for entry in item.into_entries() {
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
        insert(view, inputs, window, cx);
    }
}

pub(super) fn drop_files(
    view: &mut ResultNote,
    paths: &ExternalPaths,
    window: &mut Window,
    cx: &mut Context<ResultNote>,
) {
    cx.stop_propagation();
    insert(
        view,
        paths.paths().iter().cloned().map(Input::File).collect(),
        window,
        cx,
    );
}

pub(super) fn choose(view: &mut ResultNote, window: &mut Window, cx: &mut Context<ResultNote>) {
    let editor = view.editor.clone();
    let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("Insert screenshots".into()),
    });
    cx.spawn_in(window, async move |view, cx| {
        let files = selection.await;
        view.update_in(cx, |view, window, cx| {
            if view.editor != editor {
                return;
            }
            match files {
                Ok(Ok(Some(files))) => insert(
                    view,
                    files.into_iter().map(Input::File).collect(),
                    window,
                    cx,
                ),
                Ok(Ok(None)) => {}
                _ => {
                    view.screenshots.message = Some("Couldn’t open the image picker.");
                    cx.notify();
                }
            }
        })
        .log_err();
    })
    .detach();
}

#[gpui::test]
fn screenshot_paste_and_drop_stay_in_the_document(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let settings = settings::SettingsStore::test(cx);
        cx.set_global(settings);
        cx.set_global(db::AppDatabase::test_new());
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
    });
    let directory = tempfile::tempdir().expect("test directory");
    let work = serde_json::from_value(serde_json::json!({
        "id":Uuid::new_v4(),"title":"Interview","status":"ready","result":"Agenda",
        "meeting":{"key":"one","calendar":"Work","start":Local::now(),"title":"Interview"},
        "sections":[{"key":"live:prep:a","title":"Interview","body":"Agenda","done":false}],
        "milestone":"Finished","updated_at":chrono::Utc::now()
    }))
    .expect("meeting fixture");
    let (note, cx) = cx.add_window_view(|window, cx| {
        let mut note = ResultNote::new(
            directory.path().to_owned(),
            work,
            "Interview".into(),
            worker_faces::FACES[0],
            true,
            window,
            cx,
        );
        note.screenshots.directory = directory
            .path()
            .canonicalize()
            .expect("test path")
            .join("images");
        note.focus(window, cx);
        note
    });
    cx.simulate_resize(gpui::size(px(1050.), px(720.)));
    cx.run_until_parked();
    let mut data = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2024, 48)
        .write_to(&mut data, image::ImageFormat::Png)
        .expect("PNG");
    let path = directory.path().join("test.png");
    fs::write(&path, data.get_ref()).expect("fixture");
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        data.into_inner(),
    )));
    cx.dispatch_action(editor::actions::Paste);
    cx.run_until_parked();
    note.read_with(cx, |note, cx| {
        assert_eq!(note.screenshots.message, None);
        assert!(
            note.editor.read(cx).text(cx).contains(PREFIX),
            "document text {:?}",
            note.editor.read(cx).text(cx)
        );
    });
    assert!(cx.debug_bounds("brief-screenshot").is_some());
    note.update_in(cx, |note, window, cx| {
        drop_files(note, &ExternalPaths(vec![path].into()), window, cx);
    });
    cx.run_until_parked();
    note.read_with(cx, |note, cx| {
        let text = note.editor.read(cx).text(cx);
        assert!(text.starts_with("Agenda"));
        assert!(note.images.items.is_empty());
        let items = text.lines().filter_map(reference).collect::<Vec<_>>();
        assert_eq!(items.len(), 2);
        for (id, _) in items {
            let path = note.screenshots.directory.join(format!("{id}.png"));
            assert_eq!(
                image::image_dimensions(path).expect("retained size"),
                (2024, 48)
            );
        }
    });
    assert!(reference("![Screenshot](brainz-image:../../outside \"2x2\")").is_none());
}
