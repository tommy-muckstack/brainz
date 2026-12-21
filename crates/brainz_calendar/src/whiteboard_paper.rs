//! Convert a readable legacy scene only when the original can be retained intact.
use super::*;
use brainz_canvas::{paper, scoped_path};

fn color(item: &Value) -> usize {
    ["fill", "fillColor", "color", "background", "stroke"]
        .iter()
        .find_map(|key| item[key].as_str())
        .map_or(0, paper::nearest)
}

impl BoardStorage {
    pub(super) fn load_for_editor(&self, allow_create: bool) -> Result<Value> {
        let original = self.load(allow_create)?;
        if original.is_null() || original["version"] == 3 {
            return Ok(original);
        }
        match self.convert_legacy(&original) {
            Ok(converted) => Ok(converted),
            Err(error) => {
                log::warn!("Keeping the legacy canvas editor for this board: {error}");
                Ok(original)
            }
        }
    }

    fn convert_legacy(&self, original: &Value) -> Result<Value> {
        let (root, path, id) = {
            let pending = self
                .pending
                .lock()
                .map_err(|_| anyhow!("Canvas storage unavailable"))?;
            (
                pending.storage_root.clone().context("Missing brain")?,
                pending.path.clone(),
                pending
                    .board_id
                    .clone()
                    .unwrap_or_else(|| brainz_canvas::legacy_board_id(&pending.path)),
            )
        };
        ensure!(!path.is_symlink(), "Leave linked boards intact");
        let scene = if original["version"] == 1 && original["scene"].is_object() {
            original["scene"].clone()
        } else {
            let context = if original["version"] == 2 {
                root.join(".brainz/boards").join(&id).join("canvas.json")
            } else {
                path.with_extension("canvas.json")
            };
            let context = scoped_path(&root, &context, false)?;
            let meta = context.metadata()?;
            ensure!(meta.len() <= MAX_DOCUMENT_BYTES as u64, "Context too large");
            if original["version"] == 2 {
                for name in ["doc.ystate", "doc.yupdates"] {
                    let source = context.with_file_name(name);
                    if source.exists() {
                        ensure!(
                            source.metadata()?.modified()? <= meta.modified()?,
                            "Context precedes latest edits"
                        )
                    }
                }
            }
            serde_json::from_slice(&std::fs::read(context)?)?
        };
        ensure!(
            scene["format"] == "brainz-canvas-context"
                && matches!(scene["version"].as_u64(), Some(1 | 2)),
            "Invalid legacy scene"
        );
        let mut doc = paper::empty(
            &id,
            scene["title"]
                .as_str()
                .or(original["title"].as_str())
                .unwrap_or("Untitled canvas"),
        )?;
        let mut boxes = Vec::new();
        let mut lines = Vec::new();
        let mut objects = scene["objects"]
            .as_array()
            .context("Missing scene objects")?
            .iter()
            .collect::<Vec<_>>();
        objects.sort_by_key(|o| o["layer"].as_str());
        for o in objects {
            if o["kind"] == "connector" {
                continue;
            }
            ensure!(
                matches!(
                    o["kind"].as_str(),
                    Some("shape" | "note" | "text" | "sticky" | "card" | "image" | "edgeless-text")
                ),
                "Unsupported legacy object"
            );
            let r = &o["bounds"];
            let mut text = o["text"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or(o["link"]["title"].as_str())
                .unwrap_or_default()
                .to_owned();
            if let Some(url) = o["link"]["url"].as_str()
                && !text.contains(url)
            {
                text.push('\n');
                text.push_str(url)
            }
            let mut b = json!({"id":o["id"],"x":r["x"],"y":r["y"],"w":r["width"],"h":r["height"],"text":text,"c":color(o)});
            if o["kind"] == "image" {
                let source = o["image"]["assetId"].as_str().context("No image id")?;
                let (data, mime) = if original["version"] == 2 {
                    let (bytes, mime) = self.image(source)?;
                    (
                        base64::engine::general_purpose::STANDARD.encode(bytes),
                        mime,
                    )
                } else {
                    let image = &original["images"][source];
                    (
                        image["data"].as_str().context("Missing image")?.to_owned(),
                        image["mime"]
                            .as_str()
                            .context("Missing image type")?
                            .to_owned(),
                    )
                };
                b["img"] = json!(format!("data:{mime};base64,{data}"));
            }
            boxes.push(b)
        }
        for l in scene["connections"]
            .as_array()
            .context("Missing connections")?
        {
            let arrow = |p: &Value| {
                matches!(
                    p["marker"].as_str(),
                    Some("Arrow" | "Triangle" | "arrow" | "triangle")
                )
            };
            let (mut a, mut b) = (&l["source"], &l["target"]);
            if arrow(a) && !arrow(b) {
                std::mem::swap(&mut a, &mut b)
            }
            lines.push(json!({"id":l["id"],"a":a["objectId"],"b":b["objectId"],"arrow":arrow(b),"c":color(l)}));
        }
        ensure!(!boxes.is_empty(), "Empty legacy context");
        // Include the upper-left object on first open, even for negative world coordinates.
        for axis in ["x", "y"] {
            let min = boxes
                .iter()
                .filter_map(|b| b[axis].as_f64())
                .fold(f64::INFINITY, f64::min);
            if min < 16. || min > 400. {
                doc["view"][axis] = json!(64. - min)
            }
        }
        doc["boxes"] = Value::Array(boxes);
        doc["lines"] = Value::Array(lines);
        paper::validate(&doc)?;
        ensure!(
            serde_json::to_vec_pretty(&doc)?.len() < MAX_DOCUMENT_BYTES,
            "Converted board too large"
        );
        let hash = brainz_canvas::document_hash(&doc)?;
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| anyhow!("Canvas storage unavailable"))?;
        ensure!(
            pending.path == path
                && pending.disk_hash
                    == Some(brainz_canvas::document_hash(&read_document(&path, false)?)?)
                && !pending
                    .incremental
                    .as_ref()
                    .map(IncrementalStorage::changed_on_disk)
                    .transpose()?
                    .unwrap_or(false),
            "Canvas changed during conversion"
        );
        // Never clobber an earlier backup. Keep v2's sidecar folder in place for restoration.
        std::fs::hard_link(&path, path.with_extension("brainzboard.legacy"))?;
        write_json_atomically(&path, &doc)?;
        pending.incremental = None;
        pending.disk_hash = Some(hash);
        pending.observed_stamp = None;
        pending.board_id = Some(id);
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scene() -> Value {
        json!({"format":"brainz-canvas-context","version":1,"objects":[
 {"id":"a","kind":"shape","text":"Start","fill":"#5a82ea","bounds":{"x":-120,"y":0,"width":168,"height":80}},
 {"id":"b","kind":"note","text":"End","bounds":{"x":200,"y":0,"width":168,"height":80}}],
 "connections":[{"id":"l","source":{"objectId":"a","marker":"Triangle"},"target":{"objectId":"b","marker":"None"}}]})
    }
    #[test]
    fn legacy_conversion_retains_original_and_guards_future_saves() -> Result<()> {
        for version in [1, 2] {
            let temp = tempfile::tempdir()?;
            let path = temp.path().join("Plan.brainzboard");
            let open = || {
                let mut storage = BoardStorage::new(path.clone());
                storage.pending.get_mut().expect("pending").storage_root =
                    Some(temp.path().to_path_buf());
                storage
            };
            let original = json!({"format":"brainz-whiteboard","id":"plan","version":1,"title":"Plan","data":"AQID","scene":scene()});
            if version == 2 {
                let old = open();
                old.load(true)?;
                old.queue_incremental(StorageChange::Migrate {
                    revision: 1,
                    document: original,
                    base_hash: None,
                })?;
                old.save()?;
                old.save_context(scene())?;
            } else {
                write_json_atomically(&path, &original)?
            }
            let bytes = std::fs::read(&path)?;
            let storage = open();
            let mut d = storage.load_for_editor(false)?;
            assert_eq!(d["version"], 3);
            assert_eq!(d["boxes"][0]["c"], 4);
            assert_eq!(d["lines"][0]["a"], "b");
            assert_eq!(d["lines"][0]["arrow"], true);
            assert_eq!(
                bytes,
                std::fs::read(path.with_extension("brainzboard.legacy"))?
            );
            d["boxes"][0]["text"] = json!("Changed");
            storage.queue(1, d.clone())?;
            storage.save()?;
            assert_eq!(read_document(&path, false)?, d);
        }
        Ok(())
    }
    #[test]
    fn missing_endpoint_leaves_original_intact() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("Plan.brainzboard");
        let mut old = json!({"format":"brainz-whiteboard","id":"plan","version":1,"data":"AQID","scene":scene()});
        old["scene"]["connections"][0]["target"]["objectId"] = Value::Null;
        write_json_atomically(&path, &old)?;
        let mut storage = BoardStorage::new(path.clone());
        storage.pending.get_mut().expect("pending").storage_root = Some(root.path().to_path_buf());
        assert_eq!(storage.load_for_editor(false)?, old);
        assert!(!path.with_extension("brainzboard.legacy").exists());
        Ok(())
    }
}
