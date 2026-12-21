//! Paper Canvas v3. Z order is array order. The file is also the source for offline reads.
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

pub const COLORS: [&str; 14] = [
    "#FFFFFF", "#FCF1D5", "#E6BE58", "#D6E056", "#5A83EB", "#403926", "#F6D5CB", "#D9533F",
    "#DCD2F4", "#8A6BD1", "#BFD9B4", "#2F8F83", "#BFD8F5", "#EE8B3A",
];

pub fn empty(id: &str, title: &str) -> Result<Value> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    Ok(
        json!({"format":"brainz-whiteboard","version":3,"id":id,"title":title,"updatedAt":now,"view":{"x":0,"y":0,"z":1},"boxes":[],"lines":[]}),
    )
}

fn valid_hex(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn nearest(value: &str) -> usize {
    if !valid_hex(value) {
        return 0;
    }
    let rgb =
        |s: &str| [1, 3, 5].map(|i| i32::from_str_radix(&s[i..i + 2], 16).unwrap_or_default());
    let input = rgb(value);
    COLORS
        .iter()
        .enumerate()
        .min_by_key(|(_, hex)| {
            rgb(hex)
                .into_iter()
                .zip(input)
                .map(|(a, b)| (a - b).pow(2))
                .sum::<i32>()
        })
        .map_or(0, |(i, _)| i)
}

pub fn validate(d: &Value) -> Result<()> {
    ensure!(
        d["format"] == "brainz-whiteboard"
            && d["version"] == 3
            && d["title"].is_string()
            && d["updatedAt"].is_u64(),
        "Invalid Paper Canvas header"
    );
    if let Some(id) = d.get("id") {
        ensure!(id.as_str().is_some_and(crate::safe_id), "Invalid board id")
    }
    let v = &d["view"];
    ensure!(
        v["x"].is_number() && v["y"].is_number() && v["z"].as_f64().is_some_and(|z| z > 0.),
        "Invalid canvas view"
    );
    let boxes = d["boxes"].as_array().context("Missing boxes")?;
    let lines = d["lines"].as_array().context("Missing lines")?;
    let mut ids = HashSet::new();
    for item in boxes.iter().chain(lines) {
        ensure!(
            item["id"]
                .as_str()
                .is_some_and(|id| crate::safe_id(id) && ids.insert(id)),
            "Invalid or duplicate canvas object id"
        );
        ensure!(
            item["c"].as_u64().is_some_and(|c| c < COLORS.len() as u64),
            "Invalid palette index"
        );
    }
    let box_ids = boxes
        .iter()
        .filter_map(|b| b["id"].as_str())
        .collect::<HashSet<_>>();
    for b in boxes {
        ensure!(
            b["text"].is_string()
                && b["x"].is_number()
                && b["y"].is_number()
                && ["w", "h"]
                    .iter()
                    .all(|k| b[k].as_f64().is_some_and(|v| v > 0.)),
            "Invalid box dimensions or text"
        );
        if let Some(fc) = b.get("fc") {
            ensure!(fc.as_str().is_some_and(valid_hex), "Invalid custom color")
        }
        if let Some(img) = b.get("img") {
            let src = img.as_str().context("Invalid image")?;
            ensure!(
                ["png", "jpeg", "webp", "gif"]
                    .iter()
                    .any(|mime| src.starts_with(&format!("data:image/{mime};base64,"))),
                "Expected an embedded image"
            );
        }
    }
    for l in lines {
        ensure!(
            l["a"] != l["b"]
                && ["a", "b"]
                    .iter()
                    .all(|k| l[k].as_str().is_some_and(|id| box_ids.contains(id)))
                && l.get("arrow").is_none_or(Value::is_boolean),
            "Invalid line endpoints or arrow"
        );
    }
    Ok(())
}

pub fn context(doc: &Value) -> Result<Value> {
    validate(doc)?;
    let version = doc["updatedAt"].to_string();
    let objects=doc["boxes"].as_array().context("Missing boxes")?.iter().map(|b|{
 let color=b["fc"].as_str().unwrap_or_else(|| COLORS[b["c"].as_u64().unwrap_or_default() as usize]);
 json!({"id":b["id"],"kind":if b.get("img").is_some(){"image"}else{"shape"},"text":b["text"],"color":color,"version":version,
 "bounds":{"x":b["x"],"y":b["y"],"width":b["w"],"height":b["h"]}})
 }).collect::<Vec<_>>();
    let connections=doc["lines"].as_array().context("Missing lines")?.iter().map(|l|json!({"id":l["id"],"source":{"objectId":l["a"],"marker":"None"},"target":{"objectId":l["b"],"marker":if l["arrow"]==false{"None"}else{"Arrow"}}})).collect::<Vec<_>>();
    Ok(
        json!({"format":"brainz-canvas-context","version":2,"title":doc["title"],"objects":objects,"connections":connections,"viewport":doc["view"],"selection":[],"inView":objects}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paper_rejects_invalid_graphs_and_excludes_image_bytes() -> Result<()> {
        let mut d = empty("test", "Plan")?;
        d["boxes"] = json!([{"id":"a","text":"hello","x":2,"y":0,"w":168,"h":80,"c":0},{"id":"b","text":"","x":200,"y":0,"w":32,"h":32,"c":0,"img":"data:image/png;base64,AAAA"}]);
        d["lines"] = json!([{"id":"l","a":"a","b":"b","c":0}]);
        let ctx = context(&d)?;
        assert_eq!(ctx["connections"][0]["target"]["marker"], "Arrow");
        assert!(!ctx.to_string().contains("base64"));
        d["lines"][0]["b"] = json!("gone");
        assert!(validate(&d).is_err());
        d["lines"][0]["b"] = json!("b");
        d["lines"][0]["id"] = json!("a");
        assert!(validate(&d).is_err());
        d["lines"][0]["id"] = json!("l");
        d["boxes"][1]["img"] = json!("https://invalid.test/a.png");
        assert!(validate(&d).is_err());
        assert_eq!(nearest("#5A84EC"), 4);
        Ok(())
    }
}
