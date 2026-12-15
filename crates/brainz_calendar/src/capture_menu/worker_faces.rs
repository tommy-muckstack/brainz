use super::*;
use crate::dot_work::{Status, Work};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) struct Face {
    name: &'static str,
    body: &'static str,
    color: &'static str,
    eye_y: f32,
}

const FACES: [Face; 5] = [
    Face {
        name: "Cloud",
        body: "icons/brainz/avatar-body.svg",
        color: "Sky",
        eye_y: 48.,
    },
    Face {
        name: "Cat",
        body: "icons/brainz/avatar-cat.svg",
        color: "Coral",
        eye_y: 53.,
    },
    Face {
        name: "Ghost",
        body: "icons/brainz/avatar-ghost.svg",
        color: "Lilac",
        eye_y: 40.,
    },
    Face {
        name: "Bunny",
        body: "icons/brainz/avatar-bunny.svg",
        color: "Sage",
        eye_y: 55.,
    },
    Face {
        name: "Gumdrop",
        body: "icons/brainz/avatar-gumdrop.svg",
        color: "Amber",
        eye_y: 47.,
    },
];

pub(super) fn running(work: &Work) -> bool {
    matches!(work.status, Status::Working | Status::Stopping)
}

#[derive(Default)]
pub(super) struct Faces {
    scope: Option<(PathBuf, DotMode)>,
    slots: [Option<Uuid>; FACES.len()],
}

impl Faces {
    pub(super) fn update(&mut self, root: &Path, inbox: &DotInbox) {
        if !self
            .scope
            .as_ref()
            .is_some_and(|(path, mode)| path == root && *mode == inbox.mode)
        {
            self.scope = Some((root.to_owned(), inbox.mode));
            self.slots.fill(None);
        }

        let status = |id: Uuid| {
            inbox
                .items
                .iter()
                .find(|work| work.id == id)
                .map(|work| work.status)
        };
        for slot in &mut self.slots {
            if slot.and_then(status).is_none() {
                *slot = None;
            }
        }
        // Keep the same face on decisions and results until a live job needs it.
        for work in inbox.items.iter().filter(|work| running(work)) {
            if self.slots.contains(&Some(work.id)) {
                continue;
            }
            let available = self
                .slots
                .iter_mut()
                .filter_map(|slot| {
                    let priority = match slot.and_then(status) {
                        Some(Status::Working | Status::Stopping) => return None,
                        Some(Status::NeedsYou | Status::Queued) => 2,
                        Some(_) => 1,
                        None => 0,
                    };
                    Some((priority, slot))
                })
                .min_by_key(|(priority, _)| *priority);
            if let Some((_, slot)) = available {
                *slot = Some(work.id);
            }
        }
    }

    pub(super) fn position(&self, id: Uuid) -> usize {
        self.slots
            .iter()
            .position(|slot| *slot == Some(id))
            .unwrap_or(FACES.len())
    }

    pub(super) fn get(&self, id: Uuid) -> Option<Face> {
        FACES.get(self.position(id)).copied()
    }
}

impl Face {
    pub(super) fn label(self, work: &Work) -> String {
        format!(
            "Show {} · {} · {}",
            work.title,
            self.name,
            work.status.label()
        )
    }

    pub(super) fn render(self, width: f32) -> Div {
        let scale = width / 120.;
        let color = ui::BRAINZ_TAB_COLORS
            .iter()
            .find(|(name, _)| *name == self.color)
            .map_or(0x9aa5b1, |(_, color)| *color);
        let oval = |x: f32, y: f32, w: f32, h: f32, fill: u32| {
            div()
                .absolute()
                .left(px(x * scale))
                .top(px(y * scale))
                .w(px(w * scale))
                .h(px(h * scale))
                .rounded_full()
                .bg(gpui::rgb(fill))
        };
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(100. * scale))
            .child(
                gpui::svg()
                    .absolute()
                    .size_full()
                    .path(self.body)
                    .text_color(gpui::rgb(color)),
            )
            .child(oval(38., self.eye_y - 19., 19., 9., 0xfff9e6).opacity(0.56))
            .children([39., 70.].map(|x| oval(x, self.eye_y, 11., 20., 0x2b2b2b)))
            .children([25., 80.].map(|x| oval(x, self.eye_y + 19., 15., 7., 0xf17970).opacity(0.6)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Status::*;

    fn snapshot(items: &[(u128, Status)]) -> DotInbox {
        let items: Vec<_> = items
            .iter()
            .map(|(id, status)| {
                serde_json::json!({
                    "id":Uuid::from_u128(*id), "title":format!("Job {id}"), "status":status,
                    "milestone":"Reviewing", "updated_at":"2026-12-15T10:00:00Z",
                    "project_id":if *id==2 {"brainz"} else {"growth"}
                })
            })
            .collect();
        let mut inbox: DotInbox = serde_json::from_value(serde_json::json!({
            "version":1,"mode":"codex","items":items
        }))
        .expect("test worker snapshot");
        inbox.signed_in = true;
        inbox
    }

    #[test]
    fn reserves_distinct_faces_for_continuing_jobs_within_a_brain() {
        let mut faces = Faces::default();
        let root = Path::new("one");
        let mut inbox = snapshot(&[
            (1, Working),
            (2, Working),
            (3, Working),
            (4, Working),
            (5, Stopping),
            (6, Queued),
        ]);
        faces.update(root, &inbox);
        let assigned: Vec<_> = inbox
            .items
            .iter()
            .filter_map(|work| faces.get(work.id))
            .collect();
        assert_eq!(assigned.len(), 5);
        assert_eq!(
            assigned
                .iter()
                .map(|face| face.body)
                .collect::<HashSet<_>>()
                .len(),
            5
        );
        assert_eq!(
            assigned
                .iter()
                .map(|face| face.color)
                .collect::<HashSet<_>>()
                .len(),
            5
        );
        assert!(faces.get(Uuid::from_u128(6)).is_none());
        let original = faces.slots;
        inbox.items.reverse();
        faces.update(root, &inbox);
        assert_eq!(faces.slots, original);

        faces.update(
            root,
            &snapshot(&[
                (1, NeedsYou),
                (2, Ready),
                (3, Working),
                (4, Working),
                (5, Working),
                (6, Working),
            ]),
        );
        assert_eq!(faces.position(Uuid::from_u128(1)), 0);
        assert_eq!(faces.position(Uuid::from_u128(6)), 1);
        assert!(faces.get(Uuid::from_u128(2)).is_none());
        faces.update(root, &snapshot(&[(2, Working), (6, Working)]));
        assert_eq!(faces.position(Uuid::from_u128(6)), 1);
        assert_eq!(faces.position(Uuid::from_u128(2)), 0);
        faces.update(Path::new("two"), &snapshot(&[(6, Working)]));
        assert_eq!(faces.position(Uuid::from_u128(6)), 0);
        assert!(faces.get(Uuid::from_u128(2)).is_none());
    }

    #[gpui::test]
    fn five_portraits_fit_and_open_the_matching_card(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_reduce_motion(true);
        });
        let directory = tempfile::tempdir().expect("test folder");
        let (menu, cx) = cx.add_window_view(|window, cx| {
            MenuView::new(
                None,
                vec![],
                vec![],
                vec![],
                directory.path().into(),
                false,
                false,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(MENU_WIDTH, MENU_HEIGHT));
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            let inbox = snapshot(&[
                (1, Working),
                (2, Working),
                (3, Working),
                (4, Working),
                (5, Working),
                (6, Queued),
            ]);
            cx.default_global::<MenuState>()
                .worker_faces
                .update(&menu.dot_root, &inbox);
            menu.dot_inbox = Some(inbox);
            menu.dot_online = true;
            menu.dot_expanded = false;
            cx.notify();
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("crew-portrait-0").expect("first worker");
        let last = cx.debug_bounds("crew-portrait-4").expect("last worker");
        assert_eq!(first.top(), last.top());
        assert!(last.right() <= MENU_WIDTH);
        assert!(cx.debug_bounds("crew-portrait-5").is_none());
        cx.simulate_click(last.center(), Default::default());
        cx.run_until_parked();
        menu.read_with(cx, |menu, _| {
            assert_eq!(menu.selected_worker, Some(Uuid::from_u128(5)))
        });
        let card = cx.debug_bounds("worker-card-4").expect("fifth task");
        assert!(
            card.right() <= MENU_WIDTH && card.left() >= px(0.),
            "{card:?}"
        );
        cx.simulate_click(first.center(), Default::default());
        cx.run_until_parked();
        let card = cx.debug_bounds("worker-card-0").expect("first task");
        assert!(
            card.left() >= px(0.) && card.right() <= MENU_WIDTH,
            "{card:?}"
        );
        menu.update(cx, |menu, cx| {
            menu.projects.selected = Some("brainz".into());
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("crew-portrait-0").is_some());
        assert!(cx.debug_bounds("crew-portrait-1").is_none());
        menu.update(cx, |menu, cx| {
            menu.dot_online = false;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("crew-portrait-0").is_none());
    }
}
