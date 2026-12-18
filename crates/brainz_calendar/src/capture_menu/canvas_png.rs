//! Export just the drawing, including offscreen nodes, without capturing the desktop.
use super::*;
use anyhow::{Context as _, Result};
use resvg::{tiny_skia, usvg};
use std::fmt::Write as _;

fn color(index: u8) -> u32 {
    PALETTE.get(index as usize).copied().unwrap_or(PALETTE[0])
}

fn render(drawing: &Drawing) -> Result<Vec<u8>> {
    let mut bounds = (f32::MAX, f32::MAX, 0_f32, 0_f32);
    let mut include = |(x, y): (f32, f32)| {
        bounds.0 = bounds.0.min(x);
        bounds.1 = bounds.1.min(y);
        bounds.2 = bounds.2.max(x);
        bounds.3 = bounds.3.max(y);
    };
    let mut body = String::new();
    for edge in &drawing.edges {
        let (start, end) = drawing.segment(edge);
        include(start);
        include(end);
        let (x, y) = start;
        let length = (end.0 - x).hypot(end.1 - y);
        let angle = (end.1 - y).atan2(end.0 - x).to_degrees();
        let color = color(edge.color);
        let base = (length - 10.).max(0.);
        write!(
            body,
            r##"<g transform="translate({x} {y}) rotate({angle})"><path d="M0 0 H{length}" stroke="#{color:06x}" stroke-width="1.8"/><path d="M{base} -5 L{length} 0 L{base} 5Z" fill="#{color:06x}"/></g>"##
        )?;
    }
    for node in &drawing.nodes {
        let (x, y, w, h) = (node.x, node.y, node.w, node.h);
        include((x, y));
        include((x + w, y + h));
        let color = color(node.color);
        if node.boxed {
            write!(
                body,
                r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" stroke="#{color:06x}" fill="#{color:06x}" fill-opacity=".18"/>"##
            )?;
        }
        let label = node
            .label
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let (x, anchor) = if node.boxed {
            (x + w / 2., "middle")
        } else {
            (x + 6., "start")
        };
        let y = y + h / 2. + 4.;
        let ink = if !node.boxed && node.color != 0 {
            color
        } else {
            0x1b2733
        };
        let size = ((w - 12.).max(1.) / (label.chars().count().max(1) as f32 * 0.58)).min(13.);
        write!(
            body,
            r##"<text x="{x}" y="{y}" font-size="{size}" text-anchor="{anchor}" fill="#{ink:06x}" font-family="Google Sans, Helvetica, Arial, sans-serif">{label}</text>"##
        )?;
    }
    anyhow::ensure!(!body.is_empty(), "Empty canvas");
    let (left, top, right, bottom) = bounds;
    let (w, h) = ((right - left + 40.).ceil(), (bottom - top + 40.).ceil());
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{} {} {w} {h}">{body}</svg>"#,
        left - 20.,
        top - 20.
    );
    rasterize(&svg)
}

pub(in super::super) fn rasterize(svg: &str) -> Result<Vec<u8>> {
    let mut options = usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(svg, &options)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = 2_f32.min(4096. / w.max(h));
    let mut image = tiny_skia::Pixmap::new((w * scale).ceil() as u32, (h * scale).ceil() as u32)
        .context("Invalid canvas size")?;
    image.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut image.as_mut(),
    );
    Ok(image.encode_png()?)
}

impl Board {
    pub(super) fn copy_png(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.field.is_some() {
            self.commit(window, cx);
        }
        self.cancel_drag();
        self.export = Some("Copying…");
        cx.notify();
        let drawing = self.drawing.clone();
        cx.spawn(async move |this, cx| {
            let png = cx
                .background_spawn(async move { render(&drawing) })
                .await
                .log_err();
            this.update(cx, |board, cx| {
                board.export = Some(if let Some(bytes) = png {
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                        ImageFormat::Png,
                        bytes,
                    )));
                    "PNG copied"
                } else {
                    "Couldn’t copy PNG"
                });
                cx.notify();
            })
            .log_err();
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            this.update(cx, |board, cx| {
                board.export = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[test]
fn diagram_only_png_has_visible_ink_and_escaped_text() -> Result<()> {
    let drawing = Drawing {
        v: 2,
        nodes: vec![Node {
            x: 20.,
            y: 10.,
            w: 128.,
            h: 52.,
            label: "A < B & C".into(),
            boxed: true,
            color: 2,
        }],
        edges: Vec::new(),
    };
    let image = image::load_from_memory(&render(&drawing)?)?.to_rgba8();
    assert_eq!(image.dimensions(), (336, 184));
    assert!(image.pixels().any(|pixel| pixel[0] < 75 && pixel[1] < 90));
    Ok(())
}
