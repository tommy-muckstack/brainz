//! Draw only fixed, local shapes. Labels never enter attributes, paths or styles.
use super::*;
use codex_work::wireframe::{Frame, Layout};

pub(super) struct Sheet;

impl gpui::Asset for Sheet {
    type Source = Vec<Frame>;
    type Output = Option<Arc<Image>>;
    fn load(
        frames: Vec<Frame>,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            super::brief_canvas::rasterize(&svg(&frames))
                .log_err()
                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
        }
    }
}

const INK: &str = "#1b2733";
const GRAY: &str = "#68717c";
const ACCENT: &str = "#ed592e";
const RULE: &str = "#dcdfe3";
const PALE: &str = "#f4f4f6";
const WHITE: &str = "#ffffff";

fn rect(x: i32, y: i32, w: i32, h: i32, r: i32, fill: &str, stroke: &str) -> String {
    format!(
        r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}" stroke="{stroke}"/>"#
    )
}

fn ghost(x: i32, y: i32, w: i32, h: i32) -> String {
    rect(x, y, w, h, h / 2, "#dedee2", "none")
}

fn text(value: &str, x: i32, y: i32, width: i32, size: i32, color: &str, anchor: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return String::new();
    }
    let advance: f32 = value
        .chars()
        .map(|ch| match ch {
            'i' | 'j' | 'l' | ' ' | '.' | ',' | 't' | 'r' | 'f' => 0.36,
            'm' | 'w' | 'M' | 'W' => 0.96,
            _ if !ch.is_ascii() => 1.06,
            _ if ch.is_uppercase() => 0.76,
            _ => 0.61,
        })
        .sum();
    let size = (size as f32).min(width as f32 / advance);
    let label = value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<text x="{x}" y="{y}" font-size="{size}" text-anchor="{anchor}" fill="{color}">{label}</text>"#
    )
}

fn star(x: i32, y: i32, color: &str) -> String {
    format!(
        r#"<path transform="translate({x} {y})" d="M0 -8 Q1 -1 8 0 Q1 1 0 8 Q-1 1 -8 0 Q-1 -1 0 -8" fill="{color}"/>"#
    )
}

fn shell() -> String {
    let mut out = rect(1, 1, 718, 342, 14, WHITE, RULE);
    out.push_str(r##"<path d="M57 1H15Q1 1 1 15V329Q1 343 15 343H57Z" fill="#f4f4f6" stroke="#dcdfe3"/><path d="M57 45 H719" stroke="#dcdfe3"/>"##);
    for y in [18, 52, 86, 120] {
        out += &rect(19, y, 20, 20, 5, "#c9cbd0", "none");
    }
    out + &ghost(74, 19, 85, 8)
}

fn skeleton(width: i32) -> String {
    let mut out = String::new();
    for i in 0..3 {
        out += &rect(
            74 + i * (width + 12) / 3,
            62,
            (width - 24) / 3,
            63,
            10,
            PALE,
            RULE,
        );
    }
    for i in 0..4 {
        out += &rect(74, 140 + 25 * i, width - width * i / 7, 12, 6, PALE, "none");
    }
    out
}

fn workspace(frame: &Frame) -> String {
    let mut out = shell() + &ghost(630, 19, 39, 8) + &rect(686, 17, 12, 11, 2, "none", GRAY);
    out += &rect(156, 129, 465, 79, 15, WHITE, RULE);
    out += &text(&frame.title, 389, 106, 375, 24, INK, "middle");
    out += &star(
        389 - (frame.title.chars().count() as i32 * 6).min(188) - 17,
        98,
        ACCENT,
    );
    out += &text(&frame.detail, 171, 157, 425, 14, GRAY, "start");
    out += &text("+", 172, 196, 18, 18, GRAY, "start");
    out += &rect(584, 173, 23, 23, 12, ACCENT, "none");
    out += &ghost(156, 229, 74, 7);
    out += &ghost(584, 229, 37, 7);
    for i in 0..3 {
        let x = 156 + 159 * i;
        out += &rect(x, 246, 147, 60, 9, PALE, RULE);
        if let Some(label) = frame.labels.get(i as usize).filter(|s| !s.is_empty()) {
            out += &text(label, x + 11, 266, 125, 12, INK, "start");
        } else {
            out += &ghost(x + 11, 258, 74, 6);
        }
        out += &ghost(x + 11, 274, 125, 6);
        out += &ghost(x + 11, 285, 57, 6);
    }
    out
}

fn assistant(frame: &Frame) -> String {
    let docked = frame.layout == Layout::Sidebar;
    let mut out = shell();
    let (x, y, w, h) = if docked {
        out += &skeleton(364);
        out += &rect(66, 54, 380, 279, 10, "none", "#ff9a80");
        out += &rect(412, 8, 30, 30, 8, ACCENT, "none");
        out += &rect(421, 18, 12, 10, 1, "none", WHITE);
        out += r##"<path d="M429 18v10M456 1v342" stroke="#dcdfe3"/>"##;
        (456, 1, 263, 342)
    } else {
        out += &skeleton(628);
        out += &ghost(630, 19, 39, 8);
        out += &rect(652, 276, 48, 48, 24, ACCENT, "none");
        out += &star(676, 300, WHITE);
        out += r#"<g filter="url(#lift)">"#;
        out += &rect(444, 65, 256, 199, 12, WHITE, RULE);
        out += "</g>";
        out += &rect(444, 102, 256, 1, 0, RULE, "none");
        (444, 65, 256, 199)
    };
    out += &rect(x + 15, y + 17, 8, 8, 4, ACCENT, "none");
    out += &text(&frame.title, x + 31, y + 25, w - 43, 14, ACCENT, "start");
    out += &rect(x + w - 141, y + 53, 126, 25, 12, PALE, "none");
    out += &ghost(x + w - 129, y + 62, 100, 7);
    for i in 0..3 {
        out += &ghost(x + 14, y + 85 + 11 * i, if i == 2 { 96 } else { 181 }, 6);
    }
    if let Some(label) = frame.labels.first().filter(|s| !s.is_empty()) {
        out += &rect(x + 14, y + h - 79, 118, 22, 11, WHITE, "#ffaf99");
        out += &text(label, x + 24, y + h - 64, 85, 12, ACCENT, "start");
        out += &text("×", x + 119, y + h - 64, 12, 13, ACCENT, "middle");
    }
    out += &rect(x + 14, y + h - 49, w - 28, 35, 17, WHITE, RULE);
    out += &rect(x + w - 42, y + h - 43, 23, 23, 12, ACCENT, "none");
    out + &text(&frame.detail, x + 28, y + h - 27, w - 79, 13, GRAY, "start")
}

fn modal(frame: &Frame) -> String {
    let mut out = shell() + &skeleton(628);
    out += r##"<path d="M57 45H719V329Q719 343 705 343H57Z" fill="#232834" opacity=".12"/><g filter="url(#lift)">"##;
    out += &rect(202, 81, 372, 193, 16, WHITE, "none");
    out += "</g>";
    out += &text(&frame.title, 388, 127, 323, 21, INK, "middle");
    out += &text(&frame.detail, 388, 151, 328, 14, GRAY, "middle");
    out += &rect(254, 174, 268, 42, 10, ACCENT, "none");
    out += &text(&frame.primary, 388, 200, 244, 16, WHITE, "middle");
    out += &text(&frame.secondary, 388, 249, 228, 14, GRAY, "middle");
    if !frame.callout.is_empty() {
        let (y, radius, height) = if frame.secondary.is_empty() {
            (195, 146, 31)
        } else {
            (
                244,
                (frame.secondary.chars().count() as i32 * 4 + 18).clamp(56, 126),
                18,
            )
        };
        out += &format!(
            r#"<ellipse cx="388" cy="{y}" rx="{radius}" ry="{height}" transform="rotate(-2 388 {y})" stroke="{ACCENT}" stroke-width="1.6" fill="none"/><path d="M{} {}Q474 281 497 310" fill="none" stroke="{ACCENT}" stroke-width="1.6"/><g font-family="Bradley Hand, Chalkboard, Helvetica" transform="rotate(-4 505 323)">"#,
            388 + radius / 2,
            y + height - 4
        );
        out += &text(&frame.callout, 506, 324, 201, 22, ACCENT, "start");
        out += "</g>";
    }
    out
}

fn browser(width: i32) -> String {
    let mut out = rect(1, 1, width - 2, 342, 14, WHITE, RULE);
    for x in [16, 28, 40] {
        out += &rect(x, 14, 6, 6, 3, "#cfd3d8", "none");
    }
    out + &rect(1, 32, width - 2, 1, 0, RULE, "none")
}

fn form(frame: &Frame) -> String {
    let mut out = browser(420);
    out += &text(&frame.title, 210, 68, 355, 21, INK, "middle");
    out += &text(&frame.detail, 210, 90, 350, 13, GRAY, "middle");
    let mut top = 108;
    if !frame.secondary.is_empty() {
        out += &rect(51, top, 318, 36, 18, WHITE, RULE);
        out += &text(&frame.secondary, 210, top + 23, 285, 14, INK, "middle");
        out += &rect(51, 155, 318, 1, 0, RULE, "none");
        top = 168;
    }
    let count = frame.labels.len().clamp(1, 3) as i32;
    let gap = (280 - top) / count;
    for i in 0..count {
        let y = top + i * gap;
        out += &rect(51, y, 318, (gap - 6).min(40), 14, PALE, "none");
        if let Some(label) = frame.labels.get(i as usize) {
            out += &text(
                label,
                68,
                y + ((gap - 6).min(40) / 2) + 5,
                280,
                14,
                GRAY,
                "start",
            );
        }
    }
    out += &rect(51, 283, 318, 39, 20, INK, "none");
    out + &text(&frame.primary, 210, 308, 282, 15, WHITE, "middle")
}

fn dashboard(frame: &Frame) -> String {
    let mut out = browser(720) + &ghost(270, 11, 178, 11);
    out += &text(&frame.title, 21, 63, 320, 17, INK, "start");
    for i in 0..4 {
        out += &ghost(370 + i * 83, 55, 59, 7);
    }
    let charts = [
        "M0 40L15 32 38 29 55 20 73 22 96 6",
        "M5 44V25M20 44V18M35 44V32M50 44V13M65 44V19M80 44V7M95 44V12",
        "M0 40Q24 30 49 30T96 7",
        "M0 6h95M0 17h71M0 28h54M0 39h35",
        "M0 42H18V37H42V24H66V20H82V9H96",
        "M0 42Q30 34 51 25T96 10M0 42Q19 39 46 38T96 24",
    ];
    for (index, path) in charts.iter().enumerate() {
        let x = 20 + (index as i32 % 3) * 230;
        let y = 80 + (index as i32 / 3) * 88;
        out += &rect(x, y, 218, 78, 9, WHITE, RULE);
        if let Some(label) = frame.labels.get(index) {
            out += &text(label, x + 12, y + 21, 190, 13, GRAY, "start");
        } else {
            out += &ghost(x + 12, y + 14, 67, 7);
        }
        out += &rect(x + 12, y + 36, 51, 11, 5, INK, "none");
        out += &ghost(x + 12, y + 57, 73, 4);
        let stroke = if matches!(index, 1 | 3) { 7.0 } else { 1.8 };
        out += &format!(
            r#"<path transform="translate({} {})" d="{path}" stroke="{INK}" stroke-width="{stroke}" fill="none"/>"#,
            x + 105,
            y + 20
        );
    }
    out += &rect(20, 256, 678, 68, 9, WHITE, RULE);
    for y in [274, 297] {
        out += &ghost(34, y, 100, 6);
        out += &ghost(212, y, 418, 6);
        out += &rect(212, y, if y == 274 { 280 } else { 165 }, 6, 3, INK, "none");
        out += &rect(663, y - 1, 8, 8, 4, INK, "none");
    }
    out
}

fn inline(frame: &Frame) -> String {
    let mut out = shell();
    for y in [73, 121, 242, 290] {
        out += &rect(86, y, 17, 17, 4, PALE, RULE);
        out += &ghost(119, y + 5, 146, 7);
        out += &ghost(316, y + 5, 102, 7);
        out += &ghost(567, y + 5, 80, 7);
    }
    out += &rect(73, 156, 630, 66, 10, "#fff7f3", "#ffb09c");
    out += &star(97, 188, ACCENT);
    out += &text(&frame.title, 120, 183, 371, 17, INK, "start");
    out += &text(&frame.detail, 120, 205, 381, 13, GRAY, "start");
    out += &rect(521, 171, 165, 36, 8, ACCENT, "none");
    out + &text(&frame.primary, 604, 194, 150, 14, WHITE, "middle")
}

pub(super) fn size(frames: &[Frame]) -> (i32, i32) {
    let forms = frames.iter().all(|frame| frame.layout == Layout::Form);
    match (forms, frames.len()) {
        (true, 2) => (892, 402),
        (true, _) => (444, 402),
        (false, 2) => (744, 804),
        _ => (744, 402),
    }
}

fn svg(frames: &[Frame]) -> String {
    let (width, height) = size(frames);
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" font-family="Helvetica Neue, Helvetica, Arial, sans-serif"><defs><filter id="lift" x="-35%" y="-50%" width="170%" height="205%"><feDropShadow dx="0" dy="9" stdDeviation="13" flood-opacity=".16"/></filter></defs>"#
    );
    for (i, frame) in frames.iter().enumerate() {
        let panel = match frame.layout {
            Layout::Workspace => workspace(frame),
            Layout::Sidebar | Layout::Floating => assistant(frame),
            Layout::Modal => modal(frame),
            Layout::Form => form(frame),
            Layout::Dashboard => dashboard(frame),
            Layout::Inline => inline(frame),
        };
        let (mut x, y) = if width == 892 {
            (12 + 448 * i, 12)
        } else {
            (12, 12 + i * 402)
        };
        if width == 744 && frame.layout == Layout::Form {
            x += 150;
        }
        let center = if frame.layout == Layout::Form {
            210
        } else {
            360
        };
        let caption = text(
            &frame.caption,
            center,
            372,
            center * 2 - 10,
            16,
            GRAY,
            "middle",
        );
        out += &format!(r#"<g transform="translate({x} {y})">{panel}{caption}</g>"#);
    }
    out + "</svg>"
}

#[test]
fn concept_sheets_render_at_double_resolution() -> Result<()> {
    let mut frame = Frame {
        layout: Layout::Workspace,
        caption: "A starting point for new users".into(),
        title: "Welcome, Alex".into(),
        detail: "How can I help you today?".into(),
        primary: String::new(),
        secondary: String::new(),
        labels: vec![],
        callout: String::new(),
    };
    let render = |frames: &[Frame]| -> Result<()> {
        let png = super::brief_canvas::rasterize(&svg(frames))?;
        let image = image::load_from_memory(&png)?.to_rgb8();
        let (w, h) = size(frames);
        assert_eq!(image.dimensions(), (w as u32 * 2, h as u32 * 2));
        assert!(image.pixels().any(|p| p[0] < 120 && p[1] < 120));
        Ok(())
    };
    render(&[frame.clone()])?;
    frame.title = "Workspace assistant".into();
    frame.detail = "Ask anything…".into();
    frame.labels = vec!["Context".into()];
    frame.caption = "Docked beside the current page".into();
    frame.layout = Layout::Sidebar;
    let mut floating = frame.clone();
    floating.layout = Layout::Floating;
    floating.caption = "Floating above the current page".into();
    floating.labels.clear();
    render(&[frame.clone(), floating])?;
    frame.layout = Layout::Form;
    frame.caption = "Control".into();
    frame.title = "Sign in".into();
    frame.detail = String::new();
    frame.labels = vec!["Email".into(), "Password".into()];
    frame.primary = "Continue".into();
    let mut variant = frame.clone();
    variant.caption = "Variant · Single sign-on".into();
    variant.secondary = "Continue with Google".into();
    render(&[frame.clone(), variant])?;
    frame.layout = Layout::Modal;
    frame.caption = "Two ways to get started".into();
    frame.title = "Try marketing".into();
    frame.detail = "Start your free trial today".into();
    frame.primary = "Start trial".into();
    frame.secondary = "Or speak to sales".into();
    frame.callout = "Hand raiser".into();
    render(&[frame.clone()])?;
    frame.layout = Layout::Dashboard;
    frame.caption = "Illustrative metrics".into();
    frame.title = "Growth scorecard".into();
    frame.labels = [
        "Acquisition",
        "Activation",
        "Engagement",
        "Retention",
        "Expansion",
        "PLS",
    ]
    .map(str::to_owned)
    .into();
    render(&[frame.clone()])?;
    frame.layout = Layout::Inline;
    frame.caption = "Prompt at the moment of need".into();
    frame.title = "Repair approved".into();
    frame.detail = "Let the customer know work is starting.".into();
    frame.primary = "Preview text".into();
    render(&[frame])?;
    Ok(())
}
