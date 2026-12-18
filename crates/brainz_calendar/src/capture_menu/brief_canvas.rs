//! A small whiteboard inside a brief: boxes, lines between them, free text
//! and a few colors. Drag empty space for a box, double-click to type,
//! drag from a box's side dots to another box to connect them. The drawing
//! lives in the brief's text as a fenced JSON block.

use super::*;
#[path = "canvas_png.rs"]
mod png;
use editor::display_map::{BlockPlacement, BlockProperties, BlockStyle};
pub(super) use png::rasterize;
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

    fn ports(&self) -> [(f32, f32); 4] {
        let (x, y) = self.center();
        [
            (x, self.y),
            (self.x + self.w, y),
            (x, self.y + self.h),
            (self.x, y),
        ]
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
    Port { node: usize, side: usize },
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
            End::Port { node, side } => *node < nodes.len() && *side < 4,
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
                if let End::Node(at) | End::Port { node: at, .. } = end {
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

    // A nearby side handle wins even just outside the box. Dropping inside
    // the body connects on the side facing the source.
    fn target(&self, from: End, point: (f32, f32)) -> End {
        let origin = self.center_of(from);
        let mut best = End::Point([point.0, point.1]);
        let mut radius = 13.;
        for (index, item) in self.nodes.iter().enumerate().rev() {
            if matches!(from,End::Port{node,..} if node==index) {
                continue;
            }
            let ports = item.ports();
            let distance = |(x, y): (f32, f32)| (point.0 - x).hypot(point.1 - y);
            for (side, port) in ports.into_iter().enumerate() {
                let d = distance(port);
                if d < radius {
                    radius = d;
                    best = End::Port { node: index, side };
                }
            }
            if item.contains(point) {
                if radius < 13. {
                    return best;
                }
                let (x, y) = item.center();
                let (dx, dy) = (origin.0 - x, origin.1 - y);
                let side = if dx.abs() * item.h >= dy.abs() * item.w {
                    if dx > 0. { 1 } else { 3 }
                } else if dy > 0. {
                    2
                } else {
                    0
                };
                return End::Port { node: index, side };
            }
        }
        best
    }

    fn aligned(&self, index: usize, mut position: (f32, f32)) -> (f32, f32) {
        let Some(item) = self.nodes.get(index) else {
            return position;
        };
        let mut delta = (6_f32, 6_f32);
        for (other, node) in self.nodes.iter().enumerate() {
            if other == index {
                continue;
            }
            for fraction in [0., 0.5, 1.] {
                let dx = node.x - position.0 + (node.w - item.w) * fraction;
                let dy = node.y - position.1 + (node.h - item.h) * fraction;
                if dx.abs() < delta.0.abs() {
                    delta.0 = dx;
                }
                if dy.abs() < delta.1.abs() {
                    delta.1 = dy;
                }
            }
        }
        if delta.0.abs() < 6. {
            position.0 += delta.0;
        }
        if delta.1.abs() < 6. {
            position.1 += delta.1;
        }
        position
    }

    /// Where a line's end sits: on the edge of its box, facing `toward`.
    fn point(&self, end: End, toward: (f32, f32)) -> (f32, f32) {
        match end {
            End::Point([x, y]) => (x, y),
            End::Port { .. } => self.center_of(end),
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
            End::Port { node, side } => self
                .nodes
                .get(node)
                .and_then(|item| item.ports().get(side).copied())
                .unwrap_or_default(),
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
                        End::Node(_) | End::Port { .. } => None,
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
    hovered: Option<usize>,
    armed: bool,
    export: Option<&'static str>,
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
                            hovered: None,
                            armed: false,
                            export: None,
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
        self.cancel_drag();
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

        let index = self.drawing.nodes.len() - 1;
        if boxed {
            self.selected = Some(Selection::Node(index));
            self.commit(window, cx);
        } else {
            self.edit_label(index, window, cx);
        }
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_drag();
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
        if self.finish_armed(point, window, cx) {
            return;
        }
        self.selected = self.drawing.edge_at(point).map(Selection::Edge);
        if self.selected.is_none() {
            if event.click_count > 1 {
                self.add_node(
                    (point.0, point.1 - TEXT_HEIGHT / 2., TEXT_WIDTH, TEXT_HEIGHT),
                    false,
                    window,
                    cx,
                );
            } else if event.modifiers.shift {
                self.drag = Some(Drag::Line {
                    from: End::Point([point.0, point.1]),
                    to: point,
                });
            } else {
                self.drag = Some(Drag::Create {
                    from: point,
                    to: point,
                });
            }
        }
        cx.notify();
    }

    fn finish_armed(
        &mut self,
        point: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.armed
            && let Some(Drag::Line { from, .. }) = self.drag
        {
            self.armed = false;
            self.drag = Some(Drag::Line { from, to: point });
            self.release(window, cx);
            return true;
        }
        false
    }

    fn cancel_drag(&mut self) {
        self.drag = None;
        self.armed = false;
    }

    fn begin_connector(
        &mut self,
        from: End,
        to: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finish_armed(to, window, cx) {
            return;
        }
        window.focus(&self.focus, cx);
        self.drag = Some(Drag::Line { from, to });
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
        if self.finish_armed(point, window, cx) {
            return;
        }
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
        let point = self.local(event.position);
        let hovered = self.drawing.node_at(point).or_else(|| {
            self.hovered.filter(|index| {
                self.drawing.nodes.get(*index).is_some_and(|node| {
                    node.ports()
                        .iter()
                        .any(|(x, y)| (point.0 - x).hypot(point.1 - y) <= 9.)
                })
            })
        });
        if self.hovered != hovered {
            self.hovered = hovered;
            cx.notify();
        }
        let Some(drag) = self.drag else {
            return;
        };
        let width = self.width;
        match drag {
            Drag::Move { index, grab } => {
                let mut position = (point.0 - grab.0, point.1 - grab.1);
                if !event.modifiers.alt {
                    position = self.drawing.aligned(index, position);
                }
                if let Some(node) = self.drawing.nodes.get_mut(index) {
                    node.x = position.0.clamp(0., (width - node.w).max(0.));
                    node.y = position.1.clamp(0., MAX_COORDINATE - node.h);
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
                if w >= 6. || h >= 6. {
                    let rect = (from.0.min(to.0), from.1.min(to.1), w.max(48.), h.max(28.));
                    self.add_node(rect, true, window, cx);
                }
            }
            Drag::Line { from, to } => {
                let to_end = self.drawing.target(from, to);
                let start = self.drawing.center_of(from);
                let long_enough = (to.0 - start.0).hypot(to.1 - start.1) > 7.;
                if !long_enough && matches!(from, End::Port { .. }) {
                    self.armed = true;
                    self.drag = Some(Drag::Line { from, to });
                }
                if long_enough && to_end != from && self.drawing.edges.len() < MAX_EDGES {
                    self.drawing.edges.push(Edge {
                        from,
                        to: to_end,
                        color: self.color,
                    });
                    self.selected = Some(Selection::Edge(self.drawing.edges.len() - 1));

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
                self.cancel_drag();
                true
            }
            "enter" => match self.selected {
                Some(Selection::Node(index)) => {
                    self.edit_label(index, window, cx);
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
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
            .child(h_flex().gap_1().children(swatches))
            .child(div().flex_1())
            .child(
                IconButton::new(
                    "copy-canvas",
                    if self.export == Some("PNG copied") {
                        IconName::Check
                    } else {
                        IconName::Copy
                    },
                )
                .aria_label("Copy PNG")
                .tooltip(ui::Tooltip::text(self.export.unwrap_or("Copy PNG")))
                .disabled(
                    self.drawing.nodes.is_empty() && self.drawing.edges.is_empty()
                        || self.export == Some("Copying…"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.copy_png(window, cx))),
            )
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
            Some(Drag::Line { from, to }) => Some((
                drawing.point(from, to),
                drawing.center_of(drawing.target(from, to)),
                self.color,
            )),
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
            .cursor(gpui::CursorStyle::Crosshair)
            .debug_selector(|| "canvas-area".into())
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.hovered = None;
                    cx.notify();
                }
            }))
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
                    .child(
                        Label::new("Drag to draw a box · Double-click for text")
                            .color(Color::Muted),
                    ),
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
                .debug_selector(move || format!("canvas-node-{index}"))
                .cursor(if self.armed {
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

            if self.field.is_none()
                && (selected
                    || self.hovered == Some(index)
                    || matches!(self.drag,Some(Drag::Line{from:End::Port{node,..},..}) if node==index))
            {
                for (side, (x, y)) in node.ports().into_iter().enumerate() {
                    area = area.child(
                        div()
                            .id(("canvas-connect", index * 4 + side))
                            .debug_selector(move || format!("port-{index}-{side}"))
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
                                cx.listener(
                                    move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        let to = this.local(event.position);
                                        this.begin_connector(
                                            End::Port { node: index, side },
                                            to,
                                            window,
                                            cx,
                                        );
                                    },
                                ),
                            ),
                    );
                }
            }
            if selected && self.field.is_none() && !self.armed {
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
                this.cancel_drag();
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

    #[gpui::test]
    fn drawing_connecting_and_moving_boxes_in_a_brief(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Canvas","status":"ready","result":EMPTY,
            "sections":[{"key":"live:task:1","title":"Canvas","body":EMPTY,"done":false}],
            "milestone":"Finished","updated_at":chrono::Utc::now()
        }))
        .expect("canvas fixture");
        let (note, cx) = cx.add_window_view(|window, cx| {
            let mut note = ResultNote::new(
                PathBuf::new(),
                work,
                "Canvas".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            );
            note.decorate(window, cx);
            note
        });
        cx.simulate_resize(gpui::size(px(1080.), px(760.)));
        cx.run_until_parked();
        let origin = cx.debug_bounds("canvas-area").expect("visible tile").origin;
        let at = |x, y| origin + point(px(x), px(y));
        for x in [40., 250.] {
            cx.simulate_mouse_down(at(x, 42.), MouseButton::Left, Default::default());
            cx.simulate_mouse_move(at(x + 100., 102.), MouseButton::Left, Default::default());
            cx.simulate_mouse_up(at(x + 100., 102.), MouseButton::Left, Default::default());
            cx.run_until_parked();
        }
        cx.simulate_mouse_move(at(90., 72.), None, Default::default());
        cx.run_until_parked();
        let dot = cx
            .debug_bounds("port-0-1")
            .expect("right port on hover")
            .center();
        cx.simulate_click(dot, Default::default());
        cx.simulate_mouse_move(at(300., 72.), None, Default::default());
        cx.simulate_click(at(300., 72.), Default::default());
        cx.run_until_parked();
        cx.simulate_mouse_down(at(300., 72.), MouseButton::Left, Default::default());
        cx.simulate_mouse_move(at(317., 76.), MouseButton::Left, Default::default());
        cx.simulate_mouse_up(at(317., 76.), MouseButton::Left, Default::default());
        cx.run_until_parked();
        let mut drawing = note
            .read_with(cx, |note, cx| {
                Drawing::parse(note.editor.read(cx).text(cx).trim())
            })
            .expect("saved drawing");
        assert_eq!(drawing.nodes.len(), 2);
        assert_eq!(drawing.edges.len(), 1);
        let edge = &drawing.edges[0];
        assert_eq!(edge.from, End::Port { node: 0, side: 1 });
        assert_eq!(edge.to, End::Port { node: 1, side: 3 });
        let (from, to) = drawing.segment(edge);
        assert_eq!(from.1, to.1);
        assert!((to.0 - 267.).abs() < 2.);
        for (position, text) in [(at(90., 72.), "a"), (at(150., 160.), "b")] {
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            });
            cx.simulate_mouse_up(position, MouseButton::Left, Default::default());
            cx.run_until_parked();
            cx.simulate_keystrokes(text);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
        }
        let labeled = note
            .read_with(cx, |note, cx| {
                Drawing::parse(note.editor.read(cx).text(cx).trim())
            })
            .expect("edited drawing");
        assert_eq!(labeled.nodes[0].label, "a");
        assert_eq!(labeled.nodes[2].label, "b");
        assert!(!labeled.nodes[2].boxed);
        let free = drawing.target(edge.from, (165., 160.));
        assert!(matches!(free, End::Point(_)));
        drawing.remove_node(0);
        assert!(drawing.edges.is_empty());
    }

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
