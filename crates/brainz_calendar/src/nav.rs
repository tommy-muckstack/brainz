//! Brainz: the sidebar navigation. One short list at the top of the file
//! tree (Calendar, To-Do, Canvas, Themes, Connectors) replaces the row of
//! status-bar icons, so every place in the app is reachable from one spot
//! and carries a name.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use gpui::{Animation, AnimationExt, App, WeakEntity, ease_out_quint};
use ui::{Tooltip, prelude::*};
use workspace::Workspace;

pub(super) struct NavItem {
    key: &'static str,
    pub(super) label: &'static str,
    pub(super) icon: IconName,
    pub(super) action: fn() -> Box<dyn gpui::Action>,
    is_active: fn(&dyn workspace::ItemHandle, &App) -> bool,
}

pub(super) const ITEMS: &[NavItem] = &[
    NavItem {
        key: "calendar",
        label: "Calendar",
        icon: IconName::BrainzCalendar,
        action: || Box::new(crate::OpenCalendar),
        is_active: |item, _| item.downcast::<crate::CalendarView>().is_some(),
    },
    NavItem {
        key: "todo",
        label: "To-Do",
        icon: IconName::BrainzCheckboxChecked,
        action: || Box::new(crate::todo::OpenTodo),
        is_active: |item, _| item.downcast::<crate::todo::TodoView>().is_some(),
    },
    NavItem {
        key: "whiteboard",
        label: "Canvas",
        icon: IconName::BrainzWhiteboard,
        action: || Box::new(crate::whiteboard::OpenWhiteboard),
        is_active: |item, _| {
            item.downcast::<crate::whiteboard::WhiteboardView>()
                .is_some()
        },
    },
    NavItem {
        key: "themes",
        label: "Themes",
        icon: IconName::BrainzTheme,
        action: || Box::new(crate::themes::OpenThemes),
        is_active: |item, _| item.downcast::<crate::themes::ThemesView>().is_some(),
    },
    NavItem {
        key: "connectors",
        label: "Connectors",
        icon: IconName::BrainzMcp,
        action: || Box::new(crate::mcp::OpenMcp),
        is_active: |item, _| item.downcast::<crate::mcp::McpView>().is_some(),
    },
    NavItem {
        key: "people",
        label: "People",
        icon: IconName::UserGroup,
        action: || Box::new(crate::people_view::OpenPeople),
        is_active: |item, _| item.downcast::<crate::people_view::PeopleView>().is_some(),
    },
    NavItem {
        key: "permissions",
        label: "Permissions",
        icon: IconName::Lock,
        action: || Box::new(crate::access::OpenPermissions),
        is_active: |item, _| item.downcast::<crate::access::PermissionsView>().is_some(),
    },
];

/// Bumped on every fold or unfold, so the animations replay each time and
/// never on launch.
static TOGGLES: AtomicUsize = AtomicUsize::new(0);

/// Total length of the fold and unfold animations.
const FOLD: std::time::Duration = std::time::Duration::from_millis(480);
/// How long each icon or row takes once its turn comes.
const ITEM_SECONDS: f32 = 0.28;
/// The delay between one icon or row and the next.
const STAGGER_SECONDS: f32 = 0.045;

/// Where item `ix` is in its own entrance, 0 to 1, when the whole
/// animation is `delta` through.
fn staggered(delta: f32, ix: usize) -> f32 {
    ((delta * FOLD.as_secs_f32() - ix as f32 * STAGGER_SECONDS) / ITEM_SECONDS).clamp(0., 1.)
}

/// Ease-out-back: overshoots a little, then settles. The bounce.
fn back_out(t: f32) -> f32 {
    let (c1, u) = (1.9_f32, t - 1.);
    1. + (c1 + 1.) * u.powi(3) + c1 * u.powi(2)
}

/// 0 = not read yet, 1 = expanded list, 2 = collapsed to one row of icons.
static COLLAPSED: AtomicU8 = AtomicU8::new(0);

fn collapsed_file() -> std::path::PathBuf {
    paths::data_dir().join("nav-collapsed")
}

fn collapsed() -> bool {
    match COLLAPSED.load(Ordering::Relaxed) {
        0 => {
            let saved = collapsed_file().exists();
            COLLAPSED.store(if saved { 2 } else { 1 }, Ordering::Relaxed);
            saved
        }
        state => state == 2,
    }
}

/// Folds the list into a row of icons, or opens it back up, and remembers
/// the choice.
fn toggle_collapsed(window: &mut gpui::Window) {
    let collapse = !collapsed();
    COLLAPSED.store(if collapse { 2 } else { 1 }, Ordering::Relaxed);
    TOGGLES.fetch_add(1, Ordering::Relaxed);
    if collapse {
        std::fs::write(collapsed_file(), "").ok();
    } else {
        std::fs::remove_file(collapsed_file()).ok();
    }
    window.refresh();
}

/// The list, rendered by the project panel above the tree.
pub fn render(workspace: &WeakEntity<Workspace>, cx: &mut App) -> gpui::AnyElement {
    let active_item = workspace
        .upgrade()
        .and_then(|workspace| workspace.read(cx).active_item(cx));
    let failing_connectors = crate::mcp::health(cx)
        .map(|health| health.read(cx).failing().len())
        .unwrap_or(0);
    let colors = cx.theme().colors();
    let accent = colors.text_accent;

    let toggles = TOGGLES.load(Ordering::Relaxed);
    let animate = toggles > 0;
    let is_active = |item: &NavItem, cx: &App| {
        active_item
            .as_ref()
            .is_some_and(|active| (item.is_active)(active.as_ref(), cx))
    };

    if collapsed() {
        // One row of icons, each with its name on hover, and a chevron to
        // open the list again.
        // The icons spread evenly across the row; when the sidebar is too
        // narrow for all of them they keep their size and the row scrolls
        // sideways instead, with the chevron pinned at the right.
        let icons = h_flex()
            .id("brainz-nav-icons")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .justify_between()
            .gap_1()
            .children(ITEMS.iter().enumerate().map(|(ix, item)| {
                let active = is_active(item, cx);
                let trouble = item.key == "connectors" && failing_connectors > 0;
                let icon = div()
                    .id(("brainz-nav-icon", ix))
                    .relative()
                    .flex_none()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .cursor_pointer()
                    .when(active, |this| this.bg(colors.element_selected))
                    .hover(|this| this.bg(colors.element_hover))
                    .tooltip(Tooltip::text(item.label))
                    .on_click(move |_, window, cx| {
                        window.dispatch_action((item.action)(), cx);
                    })
                    .child(Icon::new(item.icon).size(IconSize::Small).color(if active {
                        Color::Default
                    } else {
                        Color::Muted
                    }))
                    .when(trouble, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .right(px(4.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(accent),
                        )
                    });
                // Folding: the icons drop into the row one after another,
                // each overshooting a touch and bouncing to rest.
                if animate {
                    icon.with_animation(
                        ("brainz-nav-icon-in", toggles * 16 + ix),
                        Animation::new(FOLD),
                        move |icon, delta| {
                            let t = staggered(delta, ix);
                            icon.top(px(-12. * (1. - back_out(t))))
                                .opacity((t * 2.).min(1.))
                        },
                    )
                    .into_any_element()
                } else {
                    icon.into_any_element()
                }
            }));
        let row = h_flex()
            .id("brainz-nav-row")
            .w_full()
            .px_1()
            .pt_2()
            .pb_1()
            .pl(px(9.))
            .gap_1()
            .items_start()
            .child(icons)
            .child(
                IconButton::new("brainz-nav-expand", IconName::ChevronDown)
                    .icon_size(IconSize::XSmall)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text("Show as a list"))
                    .on_click(|_, window, _| toggle_collapsed(window)),
            );
        if !animate {
            return row.into_any_element();
        }
        // The space the list took shrinks down to the row, so the file
        // tree below glides up instead of jumping.
        let rows = ITEMS.len() as f32;
        let full = 8. + rows * 30. + (rows - 1.) * 2. + 4. + 2.;
        return row
            .with_animation(
                ("brainz-nav-close", toggles),
                Animation::new(FOLD),
                move |row, delta| {
                    let eased = 1. - (1. - (delta * 1.3).min(1.)).powi(3);
                    row.min_h(px(full - (full - 40.) * eased))
                },
            )
            .into_any_element();
    }

    // Row padding puts the icons on the same left edge as the file tree's
    // folder icons below.
    let list = v_flex()
        .id("brainz-nav")
        .group("brainz-nav")
        .relative()
        .w_full()
        .px_1()
        .pt_2()
        .pb_1()
        .gap_0p5()
        .children(ITEMS.iter().enumerate().map(|(ix, item)| {
            let active = is_active(item, cx);
            let trouble = item.key == "connectors" && failing_connectors > 0;
            let row = h_flex()
                .id(("brainz-nav", ix))
                .relative()
                .w_full()
                .h(px(30.))
                .pl(px(13.))
                .pr(px(5.))
                .gap_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .when(active, |this| this.bg(colors.element_selected))
                .hover(|this| this.bg(colors.element_hover))
                .on_click(move |_, window, cx| {
                    window.dispatch_action((item.action)(), cx);
                })
                .when(active, |this| {
                    // The accent bar slides in from the left as an item
                    // becomes current, the one place the accent lives in
                    // the sidebar.
                    this.child(
                        div()
                            .absolute()
                            .left(px(-2.))
                            .top(px(7.))
                            .w(px(3.))
                            .h(px(16.))
                            .rounded_full()
                            .bg(accent)
                            .with_animation(
                                ("brainz-nav-bar", ix),
                                Animation::new(std::time::Duration::from_millis(260))
                                    .with_easing(ease_out_quint()),
                                |element, delta| {
                                    element.left(px(-2. - 6. * (1. - delta))).opacity(delta)
                                },
                            ),
                    )
                })
                .child(Icon::new(item.icon).size(IconSize::Small).color(if active {
                    Color::Default
                } else {
                    Color::Muted
                }))
                .child(Label::new(item.label).color(if active {
                    Color::Default
                } else {
                    Color::Muted
                }))
                .when(trouble, |this| {
                    this.child(div().flex_1()).child(
                        div()
                            .id(("brainz-nav-trouble", ix))
                            .size(px(7.))
                            .rounded_full()
                            .bg(colors.text_accent)
                            .tooltip(Tooltip::text(format!(
                                "{failing_connectors} connector(s) need attention"
                            ))),
                    )
                });
            // Unfolding: each row slides in from the left with a little
            // bounce, a beat after the one above it.
            if animate {
                row.with_animation(
                    ("brainz-nav-row-in", toggles * 16 + ix),
                    Animation::new(FOLD),
                    move |row, delta| {
                        let t = staggered(delta, ix);
                        row.left(px(-14. * (1. - back_out(t))))
                            .opacity((t * 1.6).min(1.))
                    },
                )
                .into_any_element()
            } else {
                row.into_any_element()
            }
        }))
        .child(
            div()
                .absolute()
                .top(px(9.))
                .right(px(9.))
                .visible_on_hover("brainz-nav")
                .child(
                    IconButton::new("brainz-nav-collapse", IconName::ChevronUp)
                        .icon_size(IconSize::XSmall)
                        .icon_color(Color::Muted)
                        .tooltip(Tooltip::text("Fold into a row of icons"))
                        .on_click(|_, window, _| toggle_collapsed(window)),
                ),
        );
    if !animate {
        return list.into_any_element();
    }
    // The list grows open from the height of the icon row while the rows
    // slide in, so the file tree below glides down instead of jumping.
    let rows = ITEMS.len() as f32;
    let full = 8. + rows * 30. + (rows - 1.) * 2. + 4. + 2.;
    list.with_animation(
        ("brainz-nav-open", toggles),
        Animation::new(FOLD),
        move |list, delta| {
            let eased = 1. - (1. - (delta * 1.25).min(1.)).powi(3);
            if delta >= 1. {
                list
            } else {
                list.overflow_hidden().max_h(px(40. + (full - 40.) * eased))
            }
        },
    )
    .into_any_element()
}

/// The small heading between the navigation and the file tree. `end` sits
/// at the right, for the hide/show toggle.
pub fn render_tree_heading(end: Option<gpui::AnyElement>) -> gpui::AnyElement {
    h_flex()
        .w_full()
        .pl(px(17.))
        .pr(px(9.))
        .pt_3()
        .pb_1()
        .justify_between()
        .child(
            Label::new("Notes")
                .size(LabelSize::Small)
                .color(Color::Placeholder),
        )
        .children(end)
        .into_any_element()
}
