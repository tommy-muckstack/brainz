use super::*;
use editor::display_map::{BlockPlacement, BlockProperties, BlockStyle};
use serde::{Deserialize, Serialize};

const OPEN: &str = "~~~brainz-canvas";
pub(super) const EMPTY: &str = "~~~brainz-canvas\n{\"nodes\":[],\"edges\":[]}\n~~~";
const WIDTH: f32 = 116.;
const HEIGHT: f32 = 44.;
const AREA: f32 = 212.;

#[derive(Clone, Serialize, Deserialize, Default)]
struct Drawing {
    nodes: Vec<Node>,
    edges: Vec<(usize, usize)>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Node {
    x: f32,
    y: f32,
    label: String,
    boxed: bool,
}

impl Drawing {
    fn parse(raw: &str) -> Option<Self> {
        let data = raw.strip_prefix(OPEN)?.strip_suffix("~~~")?.trim();
        if data.len() > 65536 {
            return None;
        }
        let drawing = serde_json::from_str::<Self>(data).ok()?;
        (drawing.nodes.len() <= 60
            && drawing.edges.len() <= 256
            && drawing.nodes.iter().all(|node| {
                node.label.chars().count() <= 160
                    && (0.0..=1.0).contains(&node.x)
                    && (0.0..=1.0).contains(&node.y)
            })
            && drawing.edges.iter().all(|(from, to)| {
                from != to && *from < drawing.nodes.len() && *to < drawing.nodes.len()
            }))
        .then_some(drawing)
    }

    fn remove(&mut self, index: usize) {
        if index >= self.nodes.len() {
            return;
        }
        self.nodes.remove(index);
        self.edges.retain_mut(|(from, to)| {
            if *from == index || *to == index {
                return false;
            }
            if *from > index {
                *from -= 1;
            }
            if *to > index {
                *to -= 1;
            }
            true
        });
    }
}

struct Board {
    drawing: Drawing,
    editor: gpui::WeakEntity<Editor>,
    offset: usize,
    original: String,
    width: f32,
    selected: Option<usize>,
    connect: bool,
    dragging: Option<(gpui::Point<Pixels>, f32, f32)>,
    field: Option<Entity<Editor>>,
    error: bool,
}

pub(super) fn editable_flow(flow: &brief_format::Flow, text: &str) -> bool {
    text[flow.lines.clone()].starts_with("```flow\n")
        && flow.nodes.len() <= 60
        && flow.edges.len() <= 256
        && flow
            .nodes
            .iter()
            .all(|node| node.label.chars().count() <= 160)
}

pub(super) fn blocks(
    text: &str,
    editor: &gpui::WeakEntity<Editor>,
    anchor: impl Fn(usize) -> editor::Anchor,
) -> Vec<BlockProperties<editor::Anchor>> {
    let mut blocks = Vec::new();
    let mut drawings = Vec::new();
    for flow in brief_format::flows(text)
        .into_iter()
        .filter(|flow| editable_flow(flow, text))
    {
        let columns = flow
            .nodes
            .iter()
            .map(|node| node.column)
            .max()
            .unwrap_or(0)
            .max(1);
        let rows = flow
            .nodes
            .iter()
            .map(|node| node.row)
            .max()
            .unwrap_or(0)
            .max(1);
        let nodes = flow
            .nodes
            .into_iter()
            .map(|node| Node {
                x: node.column as f32 / columns as f32,
                y: node.row as f32 / rows as f32,
                boxed: true,
                label: node.label,
            })
            .collect();
        drawings.push((
            flow.lines.start,
            flow.lines.end,
            Drawing {
                nodes,
                edges: flow.edges,
            },
        ));
    }
    for (start, _) in text.match_indices(OPEN) {
        if start != 0 && !text[..start].ends_with('\n') {
            continue;
        }
        let Some(length) = text[start..].find("\n~~~") else {
            continue;
        };
        let end = start + length + 4;
        let raw = &text[start..end];
        let Some(drawing) = Drawing::parse(raw) else {
            continue;
        };
        drawings.push((start, end, drawing));
    }
    for (start, end, drawing) in drawings {
        let editor = editor.clone();
        let raw = text[start..end].to_owned();
        blocks.push(BlockProperties {
            placement: BlockPlacement::Replace(anchor(start)..=anchor(end - 3)),
            height: Some(15),
            style: BlockStyle::Flex,
            priority: 0,
            render: Arc::new(move |context| {
                let width = (f32::from(context.max_width - context.margins.gutter.full_width())
                    - 20.)
                    .max(WIDTH + 32.);
                let board = context.window.use_keyed_state(
                    SharedString::from(format!("canvas-{}-{start}", editor.entity_id())),
                    context.app,
                    |_, _| Board {
                        drawing: drawing.clone(),
                        editor: editor.clone(),
                        offset: start,
                        original: raw.clone(),
                        width,
                        selected: None,
                        connect: false,
                        dragging: None,
                        field: None,
                        error: false,
                    },
                );
                board.update(context.app, |board, cx| {
                    if board.original != raw {
                        board.original = raw.clone();
                        board.drawing = drawing.clone();
                        board.field = None;
                        board.selected = None;
                        board.dragging = None;
                        board.connect = false;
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
        });
    }
    blocks
}

impl Board {
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = true;
        if let (Some(input), Some(node)) = (
            &self.field,
            self.selected.and_then(|i| self.drawing.nodes.get_mut(i)),
        ) {
            let label = input.read(cx).text(cx);
            if label.chars().count() > 160 {
                cx.notify();
                return;
            }
            node.label = label;
        }
        self.field = None;
        let Some(json) = serde_json::to_string(&self.drawing).log_err() else {
            return;
        };
        let text = format!("{OPEN}\n{json}\n~~~");
        let start = self.offset;
        let end = start + self.original.len();
        let changed = self
            .editor
            .update(cx, |editor, cx| {
                if editor.text(cx).get(start..end) != Some(self.original.as_str()) {
                    return false;
                }
                if self.original != text {
                    editor.transact(window, cx, |editor, window, cx| {
                        editor.edit(
                            [(
                                MultiBufferOffset(start)..MultiBufferOffset(end),
                                text.clone(),
                            )],
                            cx,
                        );
                        let caret = MultiBufferOffset(start + text.len());
                        editor.change_selections(Default::default(), window, cx, |selections| {
                            selections.select_ranges([caret..caret])
                        });
                    });
                }
                true
            })
            .log_err()
            .unwrap_or(false);
        if changed {
            self.original = text;
            self.error = false;
        }
        cx.notify();
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected.and_then(|i| self.drawing.nodes.get(i)) else {
            return;
        };
        let field = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Type a label…", window, cx);
            editor.set_text(node.label.clone(), window, cx);
            editor
        });
        window.focus(&field.focus_handle(cx), cx);
        self.field = Some(field);
        self.dragging = None;
        self.connect = false;
        cx.notify();
    }

    fn add(&mut self, boxed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawing.nodes.len() >= 60 {
            return;
        }
        let index = self.drawing.nodes.len();
        self.drawing.nodes.push(Node {
            x: (index % 3) as f32 / 2.,
            y: (index / 3 % 3) as f32 / 2.,
            label: String::new(),
            boxed,
        });
        self.selected = Some(index);
        self.commit(window, cx);
        self.rename(window, cx);
    }

    fn release(&mut self, _: &gpui::MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, x, y)) = self.dragging.take()
            && let Some(node) = self
                .selected
                .and_then(|index| self.drawing.nodes.get(index))
            && (node.x, node.y) != (x, y)
        {
            self.commit(window, cx);
        }
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let (border, surface, fill, accent, muted) = (
            colors.border,
            colors.editor_background,
            colors.elevated_surface_background,
            colors.text_accent,
            colors.text_muted,
        );
        let width = (self.width - WIDTH - 20.).max(1.);
        let height = AREA - HEIGHT - 20.;
        let positions: Vec<_> = self
            .drawing
            .nodes
            .iter()
            .map(|node| (10. + node.x * width, 10. + node.y * height))
            .collect();
        let edges = self.drawing.edges.clone();
        let points = positions.clone();
        let lines = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let at = |x, y| bounds.origin + point(px(x), px(y));
                for (from, to) in edges.iter() {
                    let (Some(&(x, y)), Some(&(tx, ty))) = (points.get(*from), points.get(*to))
                    else {
                        continue;
                    };
                    let (dx, dy) = (tx - x, ty - y);
                    let length = dx.hypot(dy);
                    if length < 1. {
                        continue;
                    }
                    let (ux, uy) = (dx / length, dy / length);
                    let pad = (WIDTH * 0.5 / ux.abs()).min(HEIGHT * 0.5 / uy.abs());
                    let end = (tx + WIDTH * 0.5 - pad * ux, ty + HEIGHT * 0.5 - pad * uy);
                    let mut path = gpui::PathBuilder::stroke(px(1.8));
                    path.move_to(at(x + WIDTH * 0.5 + pad * ux, y + HEIGHT * 0.5 + pad * uy));
                    path.line_to(at(end.0, end.1));
                    for side in [-1., 1.] {
                        path.move_to(at(end.0, end.1));
                        path.line_to(at(
                            end.0 - 8. * ux + side * 4. * uy,
                            end.1 - 8. * uy - side * 4. * ux,
                        ));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, muted);
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let mut area = div()
            .relative()
            .w_full()
            .h(px(AREA))
            .overflow_hidden()
            .bg(surface)
            .child(lines)
            .when(self.drawing.nodes.is_empty(), |area| {
                area.flex().justify_center().items_center().child(
                    Label::new("Add a box or text, then drag to arrange").color(Color::Muted),
                )
            })
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    if let Some((start, x, y)) = this.dragging
                        && let Some(node) =
                            this.selected.and_then(|i| this.drawing.nodes.get_mut(i))
                    {
                        node.x = (x + f32::from(event.position.x - start.x) / width).clamp(0., 1.);
                        node.y = (y + f32::from(event.position.y - start.y) / height).clamp(0., 1.);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release));
        for (index, (node, (x, y))) in self.drawing.nodes.iter().zip(positions).enumerate() {
            let selected = self.selected == Some(index);
            let editing = selected && self.field.is_some();
            area = area.child(
                div()
                    .id(("canvas-node", index))
                    .absolute()
                    .top(px(y))
                    .left(px(x))
                    .w(px(WIDTH))
                    .h(px(HEIGHT))
                    .p_1()
                    .rounded_md()
                    .flex()
                    .justify_center()
                    .items_center()
                    .when(node.boxed, |item| item.bg(fill))
                    .when(node.boxed || selected, |item| {
                        item.border_1()
                            .border_color(if selected { accent } else { border })
                    })
                    .cursor_pointer()
                    .hover(|item| item.bg(accent.opacity(0.15)))
                    .map(|item| {
                        if let Some(field) = self.field.as_ref().filter(|_| editing) {
                            item.child(div().w_full().child(field.clone()))
                        } else {
                            item.child(
                                Label::new(if node.label.is_empty() {
                                    "Double-click".to_string()
                                } else {
                                    node.label.clone()
                                })
                                .size(LabelSize::Small)
                                .line_clamp(2),
                            )
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.field.is_some() {
                                return;
                            }
                            if this.connect {
                                if let Some(from) = this.selected
                                    && from != index
                                {
                                    let pair = (from, index);
                                    if this.drawing.edges.contains(&pair) {
                                        this.drawing.edges.retain(|edge| *edge != pair);
                                    } else if this.drawing.edges.len() < 256 {
                                        this.drawing.edges.push(pair);
                                    }
                                    this.connect = false;
                                    this.commit(window, cx);
                                }
                                return;
                            }
                            this.selected = Some(index);
                            if event.click_count > 1 {
                                this.rename(window, cx);
                            } else if let Some(node) = this.drawing.nodes.get(index) {
                                this.dragging = Some((event.position, node.x, node.y));
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        let button = |id: &'static str, label: &'static str| {
            Button::new(id, label)
                .size(ButtonSize::Compact)
                .label_size(LabelSize::Small)
        };
        let mut tools = h_flex().gap_1().px_1().py_1().bg(fill);
        if self.field.is_some() {
            tools = tools
                .child(Label::new("Edit label").size(LabelSize::Small))
                .child(
                    button("save-label", "Done")
                        .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx))),
                )
                .child(
                    button("cancel-label", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.field = None;
                        this.error = false;
                        cx.notify();
                    })),
                );
        } else {
            tools = tools
                .child(
                    button("box", "+ Box")
                        .on_click(cx.listener(|this, _, window, cx| this.add(true, window, cx))),
                )
                .child(
                    button("text", "+ Text")
                        .on_click(cx.listener(|this, _, window, cx| this.add(false, window, cx))),
                )
                .when(self.selected.is_some(), |row| {
                    row.child(
                        button("edit-node", "Edit")
                            .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                    )
                    .child(
                        button(
                            "connect",
                            if self.connect {
                                "Pick target"
                            } else {
                                "Connect"
                            },
                        )
                        .toggle_state(self.connect)
                        .tooltip(ui::Tooltip::text(
                            "Select a second box to add or remove an arrow",
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.connect = !this.connect;
                            cx.notify();
                        })),
                    )
                    .child(
                        IconButton::new("remove-node", IconName::Trash)
                            .aria_label("Remove selected object")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(index) = this.selected.take() {
                                    this.drawing.remove(index);
                                    this.connect = false;
                                    this.commit(window, cx);
                                }
                            })),
                    )
                });
        }
        v_flex()
            .id("canvas")
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.field.is_some() {
                    this.commit(window, cx);
                }
            }))
            .w_full()
            .border_1()
            .border_color(border)
            .rounded_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.field.is_some() && event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    this.commit(window, cx);
                }
            }))
            .child(tools)
            .child(area)
            .when(self.error, |row| {
                row.child(
                    Label::new("Could not save. Check label length or reopen the canvas.")
                        .color(Color::Error),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canvas_round_trips_and_removing_a_node_preserves_other_connectors() -> Result<()> {
        let mut drawing = Drawing::parse(EMPTY).context("empty canvas")?;
        for label in ["Start", "Middle", "Finish"] {
            drawing.nodes.push(Node {
                label: label.into(),
                x: 0.5,
                y: 0.25,
                boxed: true,
            });
        }
        drawing.edges = vec![(0, 1), (1, 2), (0, 2)];
        drawing.remove(1);
        let raw = format!("{OPEN}\n{}\n~~~", serde_json::to_string(&drawing)?);
        let mut saved = Drawing::parse(&raw).context("saved canvas")?;
        assert_eq!(saved.edges, vec![(0, 1)]);
        assert_eq!(saved.nodes.last().context("last box")?.label, "Finish");
        saved.edges.push((0, 99));
        assert!(
            Drawing::parse(&format!("{OPEN}\n{}\n~~~", serde_json::to_string(&saved)?)).is_none()
        );
        Ok(())
    }
}
