//! A small whiteboard inside a brief: boxes, lines between them, free text
//! and a few colors. Pick Box and click (or drag) to drop one, type into it,
//! drag from a box's side dots to another box to connect them. The drawing
//! lives in the brief's text as a fenced JSON block.

use super::*;
use editor::display_map::{BlockPlacement, BlockProperties, BlockStyle};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};

const OPEN: &str = "~~~brainz-canvas";
pub(super) const EMPTY: &str = "~~~brainz-canvas\n{\"v\":2,\"nodes\":[],\"edges\":[]}\n~~~";
const BOX_WIDTH: f32 = 140.;
const BOX_HEIGHT: f32 = 64.;
const TEXT_WIDTH: f32 = 160.;
const TEXT_HEIGHT: f32 = 28.;
const MIN_AREA: f32 = 240.;
const TOOLBAR: f32 = 36.;
const LINE_HEIGHT: f32 = 24.;
const MAX_NODES: usize = 80;
const MAX_EDGES: usize = 256;
const MAX_LABEL: usize = 300;
const MAX_COORDINATE: f32 = 4000.;

/// Neutral, then the canvas row tints: yellow, green, blue, purple, red.
const PALETTE: [u32; 6] = [0x8a897f, 0xe2c76b, 0x7fb069, 0x5b8def, 0xa27ee8, 0xe5675a];
const PALETTE_NAMES: [&str; 6] = ["Gray", "Yellow", "Green", "Blue", "Purple", "Red"];

fn hue(color: u8) -> Hsla {
    gpui::rgb(PALETTE[usize::from(color).min(PALETTE.len() - 1)]).into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Node {
    x: f32,
    y: f32,
    #[serde(default)]
    w: f32,
    #[serde(default)]
    h: f32,
    label: String,
    boxed: bool,
    #[serde(default)]
    color: u8,
}

impl Node {
    fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }

    fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }
}

/// Either end of a line: a box it is attached to, or a free point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum End {
    Node(usize),
    Point([f32; 2]),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Edge {
    from: End,
    to: End,
    #[serde(default)]
    color: u8,
}

/// Lines as first saved, `[from, to]` box pairs, still read.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedEdge {
    Pair(usize, usize),
    Full(Edge),
}

#[derive(Deserialize)]
struct SavedDrawing {
    #[serde(default)]
    v: u8,
    nodes: Vec<Node>,
    edges: Vec<SavedEdge>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Drawing {
    v: u8,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

impl Drawing {
    fn parse(raw: &str) -> Option<Self> {
        let data = raw.strip_prefix(OPEN)?.strip_suffix("~~~")?.trim();
        if data.len() > 65536 {
            return None;
        }
        let saved = serde_json::from_str::<SavedDrawing>(data).ok()?;
        let first_version = saved.v < 2;
        let nodes: Vec<Node> = saved
            .nodes
            .into_iter()
            .map(|mut node| {
                if first_version {
                    // Spread over the old fixed board, in its 0–1 units.
                    node.x = 16. + node.x * 380.;
                    node.y = 16. + node.y * 150.;
                }
                if node.w <= 0. || node.h <= 0. {
                    (node.w, node.h) = if node.boxed {
                        (BOX_WIDTH, BOX_HEIGHT)
                    } else {
                        (TEXT_WIDTH, TEXT_HEIGHT)
                    };
                }
                node
            })
            .collect();
        let edges: Vec<Edge> = saved
            .edges
            .into_iter()
            .map(|edge| match edge {
                SavedEdge::Pair(from, to) => Edge {
                    from: End::Node(from),
                    to: End::Node(to),
                    color: 0,
                },
                SavedEdge::Full(edge) => edge,
            })
            .collect();
        let in_range = |value: f32| (0.0..=MAX_COORDINATE).contains(&value);
        let end_valid = |end: &End| match end {
            End::Node(index) => *index < nodes.len(),
            End::Point([x, y]) => in_range(*x) && in_range(*y),
        };
        let valid = nodes.len() <= MAX_NODES
            && edges.len() <= MAX_EDGES
            && nodes.iter().all(|node| {
                node.label.chars().count() <= MAX_LABEL
                    && in_range(node.x)
                    && in_range(node.y)
                    && in_range(node.w)
                    && in_range(node.h)
            })
            && edges
                .iter()
                .all(|edge| end_valid(&edge.from) && end_valid(&edge.to) && edge.from != edge.to);
        valid.then_some(Drawing { v: 2, nodes, edges })
    }

    fn remove_node(&mut self, index: usize) {
        if index >= self.nodes.len() {
            return;
        }
        self.nodes.remove(index);
        self.edges.retain_mut(|edge| {
            for end in [&mut edge.from, &mut edge.to] {
                if let End::Node(at) = end {
                    if *at == index {
                        return false;
                    }
                    if *at > index {
                        *at -= 1;
                    }
                }
            }
            true
        });
    }

    /// The topmost box or text under `point`.
    fn node_at(&self, point: (f32, f32)) -> Option<usize> {
        self.nodes.iter().rposition(|node| node.contains(point))
    }

    /// Where a line's end sits: on the edge of its box, facing `toward`.
    fn point(&self, end: End, toward: (f32, f32)) -> (f32, f32) {
        match end {
            End::Point([x, y]) => (x, y),
            End::Node(index) => {
                let Some(node) = self.nodes.get(index) else {
                    return toward;
                };
                let (cx, cy) = node.center();
                let (dx, dy) = (toward.0 - cx, toward.1 - cy);
                if dx.abs() < 0.01 && dy.abs() < 0.01 {
                    return (cx, cy);
                }
                let scale =
                    (node.w / 2. / dx.abs().max(0.01)).min(node.h / 2. / dy.abs().max(0.01));
                (cx + dx * scale, cy + dy * scale)
            }
        }
    }

    fn center_of(&self, end: End) -> (f32, f32) {
        match end {
            End::Point([x, y]) => (x, y),
            End::Node(index) => self.nodes.get(index).map(Node::center).unwrap_or_default(),
        }
    }

    /// A line's two drawn ends.
    fn segment(&self, edge: &Edge) -> ((f32, f32), (f32, f32)) {
        let from = self.point(edge.from, self.center_of(edge.to));
        let to = self.point(edge.to, self.center_of(edge.from));
        (from, to)
    }

    fn edge_at(&self, point: (f32, f32)) -> Option<usize> {
        self.edges.iter().rposition(|edge| {
            let (from, to) = self.segment(edge);
            distance_to_segment(point, from, to) <= 6.
        })
    }

    /// Height that fits everything, with room below to keep drawing.
    fn area_height(&self) -> f32 {
        let bottom = self
            .nodes
            .iter()
            .map(|node| node.y + node.h)
            .chain(self.edges.iter().flat_map(|edge| {
                [edge.from, edge.to]
                    .into_iter()
                    .filter_map(|end| match end {
                        End::Point([_, y]) => Some(y),
                        End::Node(_) => None,
                    })
            }))
            .fold(0., f32::max);
        (bottom + 72.).clamp(MIN_AREA, MAX_COORDINATE)
    }
}

fn distance_to_segment(point: (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx * dx + dy * dy;
    let t = if length < 0.01 {
        0.
    } else {
        (((point.0 - from.0) * dx + (point.1 - from.1) * dy) / length).clamp(0., 1.)
    };
    (point.0 - (from.0 + t * dx)).hypot(point.1 - (from.1 + t * dy))
}

/// Editor lines the block takes for a drawing.
fn block_lines(drawing: &Drawing) -> u32 {
    ((TOOLBAR + drawing.area_height() + 6.) / LINE_HEIGHT).ceil() as u32 + 1
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Box,
    Text,
    Line,
}

#[derive(Clone, Copy, PartialEq)]
enum Selection {
    Node(usize),
    Edge(usize),
}

#[derive(Clone, Copy)]
enum Drag {
    Move { index: usize, grab: (f32, f32) },
    Resize { index: usize },
    Create { from: (f32, f32), to: (f32, f32) },
    Line { from: End, to: (f32, f32) },
}

struct Board {
    drawing: Drawing,
    editor: gpui::WeakEntity<Editor>,
    offset: usize,
    original: String,
    width: f32,
    tool: Tool,
    color: u8,
    selected: Option<Selection>,
    drag: Option<Drag>,
    /// The label being typed, and the box or text it belongs to.
    field: Option<(usize, Entity<Editor>)>,
    confirm_remove: bool,
    error: bool,
    focus: FocusHandle,
    origin: Rc<Cell<gpui::Point<Pixels>>>,
}

pub(super) fn editable_flow(flow: &brief_format::Flow, text: &str) -> bool {
    text[flow.lines.clone()].starts_with("```flow\n")
        && flow.nodes.len() <= MAX_NODES
        && flow.edges.len() <= MAX_EDGES
        && flow
            .nodes
            .iter()
            .all(|node| node.label.chars().count() <= MAX_LABEL)
}

/// A ```flow block as a drawing: its columns and rows become box positions.
fn from_flow(flow: brief_format::Flow) -> Drawing {
    let nodes = flow
        .nodes
        .into_iter()
        .map(|node| Node {
            x: 16. + node.column as f32 * (BOX_WIDTH + 48.),
            y: 16. + node.row as f32 * (BOX_HEIGHT + 24.),
            w: BOX_WIDTH,
            h: BOX_HEIGHT,
            label: node.label,
            boxed: true,
            color: 0,
        })
        .collect();
    let edges = flow
        .edges
        .into_iter()
        .map(|(from, to)| Edge {
            from: End::Node(from),
            to: End::Node(to),
            color: 0,
        })
        .collect();
    Drawing { v: 2, nodes, edges }
}

pub(super) fn blocks(
    text: &str,
    editor: &gpui::WeakEntity<Editor>,
    anchor: impl Fn(usize) -> editor::Anchor,
) -> Vec<BlockProperties<editor::Anchor>> {
    let mut drawings = Vec::new();
    for flow in brief_format::flows(text)
        .into_iter()
        .filter(|flow| editable_flow(flow, text))
    {
        drawings.push((flow.lines.start, flow.lines.end, from_flow(flow)));
    }
    for (start, _) in text.match_indices(OPEN) {
        if start != 0 && !text[..start].ends_with('\n') {
            continue;
        }
        let Some(length) = text[start..].find("\n~~~") else {
            continue;
        };
        let end = start + length + 4;
        let Some(drawing) = Drawing::parse(&text[start..end]) else {
            continue;
        };
        drawings.push((start, end, drawing));
    }
    drawings
        .into_iter()
        .map(|(start, end, drawing)| {
            let editor = editor.clone();
            let raw = text[start..end].to_owned();
            let lines = block_lines(&drawing);
            BlockProperties {
                placement: BlockPlacement::Replace(anchor(start)..=anchor(end - 3)),
                height: Some(lines),
                style: BlockStyle::Flex,
                priority: 0,
                render: Arc::new(move |context| {
                    let width =
                        (f32::from(context.max_width - context.margins.gutter.full_width()) - 20.)
                            .max(BOX_WIDTH + 40.);
                    let board = context.window.use_keyed_state(
                        SharedString::from(format!("canvas-{}-{start}", editor.entity_id())),
                        context.app,
                        |_, cx| Board {
                            drawing: drawing.clone(),
                            editor: editor.clone(),
                            offset: start,
                            original: raw.clone(),
                            width,
                            tool: Tool::Select,
                            color: 0,
                            selected: None,
                            drag: None,
                            field: None,
                            confirm_remove: false,
                            error: false,
                            focus: cx.focus_handle(),
                            origin: Rc::default(),
                        },
                    );
                    board.update(context.app, |board, cx| {
                        if board.original != raw || board.offset != start {
                            board.original = raw.clone();
                            board.offset = start;
                            if board.drag.is_none() && board.field.is_none() {
                                board.drawing = drawing.clone();
                                board.selected = None;
                            }
                            cx.notify();
                        }
                        if board.width != width {
                            board.width = width;
                            cx.notify();
                        }
                    });
                    div()
                        .ml(context.margins.gutter.full_width())
                        .w(px(width))
                        .child(board)
                        .into_any_element()
                }),
            }
        })
        .collect()
}

impl Board {
    fn local(&self, position: gpui::Point<Pixels>) -> (f32, f32) {
        let origin = self.origin.get();
        (
            f32::from(position.x - origin.x).clamp(0., self.width),
            f32::from(position.y - origin.y).clamp(0., MAX_COORDINATE),
        )
    }

    /// Writes the drawing back into the brief's text.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.take_label(cx);
        let Some(json) = serde_json::to_string(&self.drawing).log_err() else {
            return;
        };
        let text = format!("{OPEN}\n{json}\n~~~");
        self.replace(text, window, cx);
    }

    fn replace(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.offset;
        let end = start + self.original.len();
        let original = self.original.clone();
        let changed = self
            .editor
            .update(cx, |editor, cx| {
                let current = editor.text(cx);
                if current.get(start..end) != Some(original.as_str()) {
                    return false;
                }
                // Removing the canvas takes its line break with it.
                let end = if text.is_empty() && current[end..].starts_with('\n') {
                    end + 1
                } else {
                    end
                };
                if original != text {
                    editor.transact(window, cx, |editor, _, cx| {
                        editor.edit(
                            [(
                                MultiBufferOffset(start)..MultiBufferOffset(end),
                                text.clone(),
                            )],
                            cx,
                        );
                    });
                }
                true
            })
            .log_err()
            .unwrap_or(false);
        self.error = !changed;
        if changed {
            self.original = text;
        }
        cx.notify();
    }

    /// Moves the typed label onto its box; an empty text is removed.
    fn take_label(&mut self, cx: &mut Context<Self>) {
        let Some((index, field)) = self.field.take() else {
            return;
        };
        let label: String = field.read(cx).text(cx).chars().take(MAX_LABEL).collect();
        let Some(node) = self.drawing.nodes.get_mut(index) else {
            return;
        };
        if label.trim().is_empty() && !node.boxed {
            self.drawing.remove_node(index);
            self.selected = None;
        } else {
            node.label = label;
        }
    }

    fn edit_label(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.drawing.nodes.get(index) else {
            return;
        };
        let label = node.label.clone();
        let field = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Type…", window, cx);
            editor.set_text(label, window, cx);
            editor.select_all(&Default::default(), window, cx);
            editor
        });
        window.focus(&field.focus_handle(cx), cx);
        self.field = Some((index, field));
        self.selected = Some(Selection::Node(index));
        self.drag = None;
        cx.notify();
    }

    fn add_node(
        &mut self,
        rect: (f32, f32, f32, f32),
        boxed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drawing.nodes.len() >= MAX_NODES {
            return;
        }
        let (x, y, w, h) = rect;
        self.drawing.nodes.push(Node {
            x: x.clamp(0., (self.width - w).max(0.)),
            y: y.max(0.),
            w,
            h,
            label: String::new(),
            boxed,
            color: self.color,
        });
        self.tool = Tool::Select;
        self.edit_label(self.drawing.nodes.len() - 1, window, cx);
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected.take() {
            Some(Selection::Node(index)) => {
                self.field = None;
                self.drawing.remove_node(index);
            }
            Some(Selection::Edge(index)) if index < self.drawing.edges.len() => {
                self.drawing.edges.remove(index);
            }
            _ => return,
        }
        self.commit(window, cx);
    }

    fn set_color(&mut self, color: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.color = color;
        let changed = match self.selected {
            Some(Selection::Node(index)) => self
                .drawing
                .nodes
                .get_mut(index)
                .map(|node| node.color = color)
                .is_some(),
            Some(Selection::Edge(index)) => self
                .drawing
                .edges
                .get_mut(index)
                .map(|edge| edge.color = color)
                .is_some(),
            None => false,
        };
        if changed {
            self.commit(window, cx);
        } else {
            cx.notify();
        }
    }

    fn press(&mut self, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let point = self.local(event.position);
        if self.field.is_some() {
            self.commit(window, cx);
        }
        window.focus(&self.focus, cx);
        self.confirm_remove = false;
        match self.tool {
            Tool::Select => {
                self.selected = self.drawing.edge_at(point).map(Selection::Edge);
            }
            Tool::Box => {
                self.drag = Some(Drag::Create {
                    from: point,
                    to: point,
                })
            }
            Tool::Text => {
                self.add_node(
                    (point.0, point.1 - TEXT_HEIGHT / 2., TEXT_WIDTH, TEXT_HEIGHT),
                    false,
                    window,
                    cx,
                );
            }
            Tool::Line => {
                let from = self
                    .drawing
                    .node_at(point)
                    .map(End::Node)
                    .unwrap_or(End::Point([point.0, point.1]));
                self.drag = Some(Drag::Line { from, to: point });
            }
        }
        cx.notify();
    }

    fn press_node(
        &mut self,
        index: usize,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if self.field.as_ref().is_some_and(|(at, _)| *at == index) {
            return;
        }
        if self.field.is_some() {
            self.commit(window, cx);
        }
        window.focus(&self.focus, cx);
        self.confirm_remove = false;
        let point = self.local(event.position);
        if self.tool == Tool::Line {
            self.drag = Some(Drag::Line {
                from: End::Node(index),
                to: point,
            });
            cx.notify();
            return;
        }
        self.tool = Tool::Select;
        if event.click_count > 1 {
            self.edit_label(index, window, cx);
            return;
        }
        self.selected = Some(Selection::Node(index));
        if let Some(node) = self.drawing.nodes.get(index) {
            self.drag = Some(Drag::Move {
                index,
                grab: (point.0 - node.x, point.1 - node.y),
            });
        }
        cx.notify();
    }

    fn pointer_moved(&mut self, event: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        let point = self.local(event.position);
        let width = self.width;
        match drag {
            Drag::Move { index, grab } => {
                if let Some(node) = self.drawing.nodes.get_mut(index) {
                    node.x = (point.0 - grab.0).clamp(0., (width - node.w).max(0.));
                    node.y = (point.1 - grab.1).clamp(0., MAX_COORDINATE - node.h);
                }
            }
            Drag::Resize { index } => {
                if let Some(node) = self.drawing.nodes.get_mut(index) {
                    node.w = (point.0 - node.x).clamp(48., (width - node.x).max(48.));
                    node.h = (point.1 - node.y).clamp(24., MAX_COORDINATE);
                }
            }
            Drag::Create { from, .. } => self.drag = Some(Drag::Create { from, to: point }),
            Drag::Line { from, .. } => self.drag = Some(Drag::Line { from, to: point }),
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        match drag {
            Drag::Move { .. } | Drag::Resize { .. } => {
                if Drawing::parse(&self.original).as_ref() != Some(&self.drawing) {
                    self.commit(window, cx);
                }
            }
            Drag::Create { from, to } => {
                let (w, h) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
                let rect = if w < 12. && h < 12. {
                    (
                        from.0 - BOX_WIDTH / 2.,
                        (from.1 - BOX_HEIGHT / 2.).max(0.),
                        BOX_WIDTH,
                        BOX_HEIGHT,
                    )
                } else {
                    (from.0.min(to.0), from.1.min(to.1), w.max(48.), h.max(28.))
                };
                self.add_node(rect, true, window, cx);
            }
            Drag::Line { from, to } => {
                let target = self.drawing.node_at(to);
                let to_end = match target {
                    Some(index) if End::Node(index) != from => End::Node(index),
                    _ => End::Point([to.0, to.1]),
                };
                let start = self.drawing.center_of(from);
                let long_enough = (to.0 - start.0).hypot(to.1 - start.1) > 12. || target.is_some();
                if long_enough && to_end != from && self.drawing.edges.len() < MAX_EDGES {
                    self.drawing.edges.push(Edge {
                        from,
                        to: to_end,
                        color: self.color,
                    });
                    self.selected = Some(Selection::Edge(self.drawing.edges.len() - 1));
                    self.tool = Tool::Select;
                    self.commit(window, cx);
                }
            }
        }
        cx.notify();
    }

    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if self.field.is_some() {
            if key == "enter" || key == "escape" {
                cx.stop_propagation();
                self.commit(window, cx);
            }
            return;
        }
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let handled = match key {
            "backspace" | "delete" => {
                self.delete_selected(window, cx);
                true
            }
            "escape" => {
                self.selected = None;
                self.tool = Tool::Select;
                true
            }
            "enter" => match self.selected {
                Some(Selection::Node(index)) => {
                    self.edit_label(index, window, cx);
                    true
                }
                _ => false,
            },
            "v" => {
                self.tool = Tool::Select;
                true
            }
            "r" | "b" => {
                self.tool = Tool::Box;
                true
            }
            "t" => {
                self.tool = Tool::Text;
                true
            }
            "l" => {
                self.tool = Tool::Line;
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let tool = |id: &'static str, label: &'static str, which: Tool| {
            Button::new(id, label)
                .size(ButtonSize::Compact)
                .label_size(LabelSize::Small)
                .toggle_state(self.tool == which)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.field.is_some() {
                        this.commit(window, cx);
                    }
                    this.tool = which;
                    this.confirm_remove = false;
                    cx.notify();
                }))
        };
        let swatches = (0..PALETTE.len() as u8).map(|color| {
            let current = self.color == color;
            div()
                .id(("canvas-color", usize::from(color)))
                .aria_label(PALETTE_NAMES[usize::from(color)])
                .size(px(16.))
                .rounded_full()
                .bg(hue(color))
                .border_2()
                .border_color(if current {
                    colors.text
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.set_color(color, window, cx)))
        });
        h_flex()
            .h(px(TOOLBAR))
            .px_1p5()
            .gap_1()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(colors.elevated_surface_background)
            .child(tool("canvas-select", "Select", Tool::Select))
            .child(tool("canvas-box", "Box", Tool::Box))
            .child(tool("canvas-text", "Text", Tool::Text))
            .child(tool("canvas-line", "Line", Tool::Line))
            .child(div().w_px().h_4().mx_1().bg(colors.border_variant))
            .child(h_flex().gap_1().children(swatches))
            .child(div().flex_1())
            .when(self.selected.is_some() && self.field.is_none(), |row| {
                row.child(
                    IconButton::new("canvas-delete-selected", IconName::Trash)
                        .icon_size(IconSize::Small)
                        .aria_label("Delete selected")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.delete_selected(window, cx)),
                        ),
                )
            })
            .child(
                Button::new(
                    "canvas-remove",
                    if self.confirm_remove {
                        "Remove canvas?"
                    } else {
                        "Remove"
                    },
                )
                .size(ButtonSize::Compact)
                .label_size(LabelSize::Small)
                .color(if self.confirm_remove {
                    Color::Error
                } else {
                    Color::Muted
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.confirm_remove {
                        this.field = None;
                        this.replace(String::new(), window, cx);
                    } else {
                        this.confirm_remove = true;
                        cx.notify();
                    }
                })),
            )
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let (border, surface, text_color, accent) = (
            colors.border,
            colors.editor_background,
            colors.text,
            colors.text_accent,
        );
        let height = self.drawing.area_height();
        let drawing = self.drawing.clone();
        let selected_edge = match self.selected {
            Some(Selection::Edge(index)) => Some(index),
            _ => None,
        };
        let preview = match self.drag {
            Some(Drag::Line { from, to }) => Some((drawing.point(from, to), to, self.color)),
            _ => None,
        };
        let ghost = match self.drag {
            Some(Drag::Create { from, to }) => Some((
                from.0.min(to.0),
                from.1.min(to.1),
                (to.0 - from.0).abs(),
                (to.1 - from.1).abs(),
            )),
            _ => None,
        };
        let grid = colors.border_variant.opacity(0.6);
        let origin = self.origin.clone();
        let paint = gpui::canvas(
            move |bounds, _, _| origin.set(bounds.origin),
            move |bounds, _, window, _| {
                let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y));
                // A dot grid, like a whiteboard.
                let mut y = 12.;
                while y < f32::from(bounds.size.height) {
                    let mut x = 12.;
                    while x < f32::from(bounds.size.width) {
                        window.paint_quad(gpui::fill(
                            Bounds::new(at((x, y)), gpui::size(px(1.5), px(1.5))),
                            grid,
                        ));
                        x += 20.;
                    }
                    y += 20.;
                }
                let mut arrow = |from: (f32, f32), to: (f32, f32), color: Hsla, width: f32| {
                    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                    let length = dx.hypot(dy);
                    if length < 1. {
                        return;
                    }
                    let (ux, uy) = (dx / length, dy / length);
                    let mut line = gpui::PathBuilder::stroke(px(width));
                    line.move_to(at(from));
                    line.line_to(at(to));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                    let mut head = gpui::PathBuilder::fill();
                    head.move_to(at(to));
                    head.line_to(at((to.0 - 10. * ux + 5. * uy, to.1 - 10. * uy - 5. * ux)));
                    head.line_to(at((to.0 - 10. * ux - 5. * uy, to.1 - 10. * uy + 5. * ux)));
                    head.close();
                    if let Ok(path) = head.build() {
                        window.paint_path(path, color);
                    }
                };
                for (index, edge) in drawing.edges.iter().enumerate() {
                    let (from, to) = drawing.segment(edge);
                    if selected_edge == Some(index) {
                        arrow(from, to, accent.opacity(0.35), 6.);
                    }
                    arrow(from, to, hue(edge.color), 1.8);
                }
                if let Some((from, to, color)) = preview {
                    arrow(from, to, hue(color).opacity(0.7), 1.8);
                }
            },
        )
        .absolute()
        .inset_0();

        let mut area = div()
            .id("canvas-area")
            .relative()
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .bg(surface)
            .cursor(match self.tool {
                Tool::Select => gpui::CursorStyle::Arrow,
                Tool::Text => gpui::CursorStyle::IBeam,
                Tool::Box | Tool::Line => gpui::CursorStyle::Crosshair,
            })
            .child(paint)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, event, _, cx| this.pointer_moved(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.release(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.release(window, cx)),
            );

        if self.drawing.nodes.is_empty() && self.drawing.edges.is_empty() && ghost.is_none() {
            area = area.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Label::new("Pick Box, then click to drop one").color(Color::Muted)),
            );
        }

        for (index, node) in self.drawing.nodes.iter().enumerate() {
            let selected = self.selected == Some(Selection::Node(index));
            let editing = self
                .field
                .as_ref()
                .filter(|(at, _)| *at == index)
                .map(|(_, field)| field.clone());
            let color = hue(node.color);
            let mut item = div()
                .id(("canvas-node", index))
                .absolute()
                .left(px(node.x))
                .top(px(node.y))
                .w(px(node.w))
                .h(px(node.h))
                .px_2()
                .flex()
                .items_center()
                .text_size(px(13.))
                .line_height(px(17.))
                .cursor(if self.tool == Tool::Line {
                    gpui::CursorStyle::Crosshair
                } else {
                    gpui::CursorStyle::PointingHand
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event, window, cx| {
                        this.press_node(index, event, window, cx)
                    }),
                );
            item = if node.boxed {
                item.justify_center()
                    .text_center()
                    .rounded_lg()
                    .bg(if node.color == 0 {
                        colors.elevated_surface_background
                    } else {
                        color.opacity(0.2)
                    })
                    .border_1()
                    .border_color(if selected {
                        accent
                    } else if node.color == 0 {
                        border
                    } else {
                        color.opacity(0.75)
                    })
                    .text_color(text_color)
                    .shadow_sm()
            } else {
                item.rounded_md()
                    .when(selected, |item| item.border_1().border_color(accent))
                    .text_color(if node.color == 0 { text_color } else { color })
            };
            item = match editing {
                Some(field) => item.child(div().w_full().child(field)),
                None => item.child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .when(node.label.is_empty(), |label| {
                            label.text_color(colors.text_placeholder)
                        })
                        .child(if node.label.is_empty() {
                            SharedString::from("Double-click to type")
                        } else {
                            SharedString::from(node.label.clone())
                        }),
                ),
            };
            area = area.child(item);

            if selected && self.field.is_none() {
                // Dots on each side start a line from this box, and the
                // corner handle resizes it.
                let (cx_, cy_) = node.center();
                let dots = [
                    (cx_, node.y - 10.),
                    (node.x + node.w + 10., cy_),
                    (cx_, node.y + node.h + 10.),
                    (node.x - 10., cy_),
                ];
                for (side, (x, y)) in dots.into_iter().enumerate() {
                    area = area.child(
                        div()
                            .id(("canvas-connect", index * 4 + side))
                            .absolute()
                            .left(px(x - 5.))
                            .top(px(y - 5.))
                            .size(px(10.))
                            .rounded_full()
                            .bg(accent)
                            .border_2()
                            .border_color(surface)
                            .cursor(gpui::CursorStyle::Crosshair)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let to = this.local(event.position);
                                    this.drag = Some(Drag::Line {
                                        from: End::Node(index),
                                        to,
                                    });
                                    cx.notify();
                                }),
                            ),
                    );
                }
                area = area.child(
                    div()
                        .id(("canvas-resize", index))
                        .absolute()
                        .left(px(node.x + node.w - 5.))
                        .top(px(node.y + node.h - 5.))
                        .size(px(10.))
                        .rounded_sm()
                        .bg(surface)
                        .border_2()
                        .border_color(accent)
                        .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.drag = Some(Drag::Resize { index });
                            }),
                        ),
                );
            }
        }

        if let Some((x, y, w, h)) = ghost {
            area = area.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .rounded_lg()
                    .border_1()
                    .border_color(hue(self.color))
                    .bg(hue(self.color).opacity(0.12)),
            );
        }

        v_flex()
            .id("canvas")
            .track_focus(&self.focus)
            .key_context("BriefCanvas")
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.field.is_some() {
                    this.commit(window, cx);
                }
                if this.selected.is_some() || this.confirm_remove {
                    this.selected = None;
                    this.confirm_remove = false;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w_full()
            .border_1()
            .border_color(border)
            .rounded_lg()
            .overflow_hidden()
            .child(self.toolbar(cx))
            .child(area)
            .when(self.error, |column| {
                column.child(
                    div().px_2().py_1().child(
                        Label::new("Couldn't save the canvas. Close and reopen the brief.")
                            .size(LabelSize::Small)
                            .color(Color::Error),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_saved_canvases_still_open_and_removing_a_box_keeps_other_lines() -> Result<()> {
        let old = "~~~brainz-canvas\n{\"nodes\":[{\"x\":0,\"y\":0,\"label\":\"Start\",\"boxed\":true},{\"x\":0.5,\"y\":0,\"label\":\"Middle\",\"boxed\":true},{\"x\":1,\"y\":1,\"label\":\"Finish\",\"boxed\":false}],\"edges\":[[0,1],[1,2],[0,2]]}\n~~~";
        let mut drawing = Drawing::parse(old).context("first version")?;
        assert_eq!(drawing.nodes[0].w, BOX_WIDTH);
        assert_eq!(drawing.nodes[2].w, TEXT_WIDTH);
        assert!(drawing.nodes[1].x > drawing.nodes[0].x);
        drawing.remove_node(1);
        assert_eq!(
            drawing.edges,
            vec![Edge {
                from: End::Node(0),
                to: End::Node(1),
                color: 0
            }]
        );
        drawing.edges.push(Edge {
            from: End::Point([10., 300.]),
            to: End::Node(0),
            color: 3,
        });
        let raw = format!("{OPEN}\n{}\n~~~", serde_json::to_string(&drawing)?);
        let saved = Drawing::parse(&raw).context("saved")?;
        assert_eq!(saved, drawing);
        assert!(saved.area_height() >= 300. + 72.);
        assert!(Drawing::parse(EMPTY).is_some());
        let broken = raw.replace("\"to\":0", "\"to\":9");
        assert!(Drawing::parse(&broken).is_none());
        Ok(())
    }

    #[test]
    fn lines_meet_box_edges_and_can_be_hit() {
        let mut drawing = Drawing::default();
        for x in [0., 300.] {
            drawing.nodes.push(Node {
                x,
                y: 0.,
                w: 100.,
                h: 50.,
                label: String::new(),
                boxed: true,
                color: 0,
            });
        }
        let edge = Edge {
            from: End::Node(0),
            to: End::Node(1),
            color: 0,
        };
        let (from, to) = drawing.segment(&edge);
        assert_eq!(from, (100., 25.));
        assert_eq!(to, (300., 25.));
        drawing.edges.push(edge);
        assert_eq!(drawing.edge_at((200., 28.)), Some(0));
        assert_eq!(drawing.edge_at((200., 60.)), None);
        assert_eq!(drawing.node_at((320., 10.)), Some(1));
    }
}
