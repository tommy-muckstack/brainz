use super::*;
use crate::dot_work::{Status, Work};
use codex_work::specialists::Role;
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
enum Character {
    Cloud,
    Cat,
    Ghost,
    Bunny,
    Gumdrop,
}

#[derive(Clone, Copy)]
pub(super) struct Face {
    character: Character,
    body: &'static str,
    color: &'static str,
    eye_y: f32,
}

pub(super) const FACES: [Face; 5] = [
    Face {
        character: Character::Cloud,
        body: "icons/brainz/avatar-body.svg",
        color: "Sky",
        eye_y: 48.,
    },
    Face {
        character: Character::Cat,
        body: "icons/brainz/avatar-cat.svg",
        color: "Coral",
        eye_y: 53.,
    },
    Face {
        character: Character::Ghost,
        body: "icons/brainz/avatar-ghost.svg",
        color: "Lilac",
        eye_y: 40.,
    },
    Face {
        character: Character::Bunny,
        body: "icons/brainz/avatar-bunny.svg",
        color: "Sage",
        eye_y: 55.,
    },
    Face {
        character: Character::Gumdrop,
        body: "icons/brainz/avatar-gumdrop.svg",
        color: "Amber",
        eye_y: 47.,
    },
];

pub(super) fn named_role(label: &str) -> Option<Role> {
    let lead = label.split(" + ").next()?;
    match lead {
        "Research" => Some(Role::Strategy),
        "Actions" => Some(Role::Brainz),
        _ => Role::ALL.into_iter().find(|role| role.name() == lead),
    }
}

pub(super) fn chosen(work: &Work) -> Option<Face> {
    let (body, color) = work.task_avatar.as_ref()?;
    quick_capture::AvatarLook::restore(body, color).map(Face::from_look)
}

pub(super) fn lead(work: &Work) -> Option<Role> {
    work.lead
        .or_else(|| work.worker.as_deref().and_then(named_role))
        .or_else(|| work.meeting.as_ref().map(|_| Role::Meetings))
}

pub(super) fn running(work: &Work) -> bool {
    matches!(work.status, Status::Working | Status::Stopping)
}

#[derive(Default)]
pub(super) struct Faces {
    scope: Option<(PathBuf, DotMode)>,
    completed: std::collections::HashMap<Uuid, Face>,
    roles: std::collections::HashMap<Uuid, Face>,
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
            self.completed.clear();
        }

        self.roles.clear();
        if inbox.mode == DotMode::Codex {
            for work in &inbox.items {
                if let Some(face) = chosen(work).or_else(|| lead(work).map(|role| role.face())) {
                    self.roles.insert(work.id, face);
                }
            }
        }
        let status = |id: Uuid| {
            inbox
                .items
                .iter()
                .find(|work| work.id == id)
                .map(|work| work.status)
        };
        // Preserve the portrait before a new job takes this worker's slot.
        self.completed.retain(|id, _| status(*id).is_some());
        for (id, face) in self.slots.iter().zip(FACES) {
            if let Some(id) = id
                && status(*id) == Some(Status::Ready)
            {
                self.completed.insert(*id, face);
            }
        }
        for slot in &mut self.slots {
            if slot.and_then(status).is_none() {
                *slot = None;
            }
        }
        // Local workers claim a slot when the scheduler actually starts them.
        for work in inbox.items.iter().filter(|work| running(work)) {
            if let Some(slot) = work.worker_slot.filter(|slot| *slot < FACES.len()) {
                for existing in &mut self.slots {
                    if *existing == Some(work.id) {
                        *existing = None;
                    }
                }
                self.slots[slot] = Some(work.id);
            }
        }
        for work in inbox
            .items
            .iter()
            .filter(|work| work.status == Status::Ready)
        {
            if let Some(face) = work.worker_slot.and_then(|slot| FACES.get(slot)) {
                self.completed.insert(work.id, *face);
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

    pub(super) fn result_face(&self, id: Uuid) -> Face {
        self.roles
            .get(&id)
            .or_else(|| self.completed.get(&id))
            .copied()
            .or_else(|| self.get(id))
            .unwrap_or_else(|| {
                // Older tasks may have finished before this avatar session started.
                FACES[id.as_u128() as usize % FACES.len()]
            })
    }

    pub(super) fn get(&self, id: Uuid) -> Option<Face> {
        self.roles
            .get(&id)
            .or_else(|| FACES.get(self.position(id)))
            .copied()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Motion {
    pub(super) id: Uuid,
    phase: f32,
    direction: f32,
    blink: bool,
}

impl MenuView {
    pub(super) fn running_workers(&self, cx: &App) -> Vec<&Work> {
        let mut jobs: Vec<_> = self
            .dot_inbox
            .iter()
            .flat_map(|inbox| &inbox.items)
            .filter(|work| running(work) && self.projects.includes(work.project_id.as_deref()))
            .collect();
        if let Some(state) = cx.try_global::<MenuState>() {
            jobs.sort_by_key(|work| state.worker_faces.position(work.id));
        }
        jobs
    }

    fn idle_workers<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = Uuid> + 'a {
        let strip = &self.worker_scroll;
        let viewport = strip.bounds();
        self.running_workers(cx)
            .into_iter()
            .enumerate()
            .filter(move |(index, work)| {
                self.dot_online
                    && self.dot_expanded
                    && !self.closing
                    && !cx.reduce_motion()
                    && work.status == Status::Working
                    && !self.dot_pending_stops.contains(&work.id)
                    && cx
                        .try_global::<MenuState>()
                        .is_some_and(|state| state.worker_faces.get(work.id).is_some())
                    && strip.bounds_for_item(*index).is_some_and(|card| {
                        let center = card.center().x + strip.offset().x;
                        center >= viewport.left() && center <= viewport.right()
                    })
            })
            .map(|(_, work)| work.id)
    }
}

// Let just one visible card move at a time so the rest of the flyout stays quiet.
pub(super) fn idle(cx: &mut Context<MenuView>) -> gpui::Task<()> {
    use rand::seq::IteratorRandom as _;
    cx.spawn(async move |this, cx| {
        let mut seen = HashSet::new();
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(rand::random_range(1400..=3400)))
                .await;
            let Ok(next) = this.update(cx, |menu, cx| {
                let mut choices = menu
                    .idle_workers(cx)
                    .filter(|id| !seen.contains(id))
                    .choose(&mut rand::rng());
                if choices.is_none() {
                    seen.clear();
                    choices = menu.idle_workers(cx).choose(&mut rand::rng());
                }
                choices
            }) else {
                break;
            };
            let Some(id) = next else { continue };
            seen.insert(id);
            let mut motion = Motion {
                id,
                phase: 0.,
                direction: if rand::random() { 1. } else { -1. },
                blink: rand::random_ratio(1, 4),
            };
            let start = cx.background_executor().now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                motion.phase = cx
                    .background_executor()
                    .now()
                    .duration_since(start)
                    .as_secs_f32();
                let Ok(playing) = this.update(cx, |menu, cx| {
                    let playing =
                        motion.phase < 1. && menu.idle_workers(cx).any(|worker| worker == id);
                    menu.worker_motion = playing.then_some(motion);
                    cx.notify();
                    playing
                }) else {
                    return;
                };
                if !playing {
                    break;
                }
            }
        }
    })
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Pose {
    lift: f32,
    glance: f32,
    look_up: f32,
    left_lid: f32,
    right_lid: f32,
    blush: f32,
}

impl Character {
    fn pose(self, time: f32, direction: f32, blink: bool) -> Pose {
        if time <= 0. || time >= 1. {
            return Pose::default();
        }
        let pulse = |center: f32, half_width: f32| {
            let weight = (1. - (time - center).abs() / half_width).clamp(0., 1.);
            weight * weight * (3. - 2. * weight)
        };
        let mut pose = Pose::default();
        let glance = direction * pulse(0.5, 0.48);
        if blink {
            pose.left_lid = pulse(0.45, 0.13);
            pose.right_lid = pose.left_lid;
            pose.glance = glance * 4.;
            return pose;
        }
        match self {
            Self::Cloud => {
                pose.lift = 7. * pulse(0.5, 0.5);
                pose.glance = glance * 9.;
                pose.look_up = 5. * pulse(0.5, 0.4);
            }
            Self::Cat => {
                pose.glance = glance * 6.;
                pose.left_lid = (pulse(0.5, 0.3) * 1.8).min(1.);
                pose.blush = 0.4 * pulse(0.5, 0.45);
            }
            Self::Ghost => {
                pose.lift = 6. * pulse(0.45, 0.45);
                pose.glance = direction * 9. * (pulse(0.28, 0.28) - pulse(0.72, 0.28));
                pose.left_lid = -0.3 * pulse(0.5, 0.45);
                pose.right_lid = pose.left_lid;
            }
            Self::Bunny => {
                pose.lift = 10. * pulse(0.3, 0.28) + 6. * pulse(0.75, 0.22);
                pose.left_lid = pulse(0.55, 0.13) + pulse(0.9, 0.09);
                pose.right_lid = pose.left_lid;
            }
            Self::Gumdrop => {
                pose.blush = pulse(0.5, 0.5);
                pose.lift = -4. * pose.blush;
                pose.left_lid = (1.4 * pose.blush).min(1.);
                pose.right_lid = pose.left_lid;
                pose.look_up = 4. * pose.blush;
            }
        }
        pose
    }
}

pub(super) struct Portrait {
    face: Face,
    pose: Pose,
}

impl Face {
    pub(super) fn from_look(look: quick_capture::AvatarLook) -> Self {
        let (body, color) = look.artwork();
        let face = FACES
            .iter()
            .find(|face| face.body == body)
            .copied()
            .unwrap_or(Face {
                body,
                color,
                eye_y: 45.,
                character: Character::Gumdrop,
            });
        Self { color, ..face }
    }

    pub(super) fn building(self, reduced_motion: bool, source: Option<&str>) -> Div {
        let logo = source.and_then(crate::mcp::logo_for);
        use gpui::{Animation, AnimationExt as _, rgb};
        let scene = move |frame: Div, time: f32| {
            let step = (time * 4.).floor().min(3.);
            let phase = time * 4. - step;
            let bounce = (phase * std::f32::consts::PI).sin().powi(2);
            let mut actor = self.greeting(phase);
            actor.pose.glance = 6. * bounce;
            actor.pose.lift += 9. * bounce;
            let mut desk = frame
                .relative()
                .w(px(218.))
                .h(px(132.))
                .child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .top(px(109.))
                        .h(px(2.))
                        .w(px(202.))
                        .bg(rgb(0xe5e9f0)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(22. + 6. * bounce))
                        .top(px(102.))
                        .w(px(54. - 8. * bounce))
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(0xe8edf5)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(12. + 5. * bounce))
                        .top(px(42.))
                        .child(actor.render(74.)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(108.))
                        .top(px(18.))
                        .w(px(91.))
                        .h(px(90.))
                        .rounded_lg()
                        .bg(rgb(0xf7f9fc))
                        .border_1()
                        .border_color(rgb(0xdbe1eb))
                        .child(
                            h_flex().gap_1().p_2().children(
                                [0xf28b79, 0xf4c45e, 0x70c3a7]
                                    .map(|color| div().size(px(5.)).rounded_full().bg(rgb(color))),
                            ),
                        ),
                );
            for (index, (width, color)) in [(65., 0x879ee8), (46., 0x69bdad), (57., 0xf6bf62)]
                .into_iter()
                .enumerate()
            {
                let t = (time * 4. - index as f32).clamp(0., 1.);
                if t <= 0. {
                    continue;
                }
                let progress = t * t * (3. - 2. * t);
                let top = 62. + (40. + index as f32 * 19. - 62.) * progress
                    - 27. * (t * std::f32::consts::PI).sin();
                desk = desk.child(
                    div()
                        .absolute()
                        .left(px(72. + 48. * progress))
                        .top(px(top))
                        .w(px(9. + (width - 9.) * progress))
                        .h(px(11.))
                        .rounded_md()
                        .bg(rgb(color)),
                );
            }
            if let Some(path) = logo {
                let fade = (time * std::f32::consts::PI).sin().min(0.5) * 2.;
                desk = desk.child(
                    div()
                        .absolute()
                        .left(px(77.))
                        .top(px(8.))
                        .size(px(32.))
                        .rounded_full()
                        .bg(rgb(0xffffff))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(if reduced_motion { 1. } else { fade.max(0.) })
                        .child(
                            gpui::img(path.to_owned())
                                .size(px(22.))
                                .object_fit(gpui::ObjectFit::Contain),
                        ),
                );
            }
            if step == 3. {
                desk = desk.child(
                    div()
                        .absolute()
                        .left(px(180.))
                        .top(px(8. - 6. * bounce))
                        .text_color(rgb(0xea9c21))
                        .text_size(px(16. + 9. * bounce))
                        .child("✦"),
                );
            }
            desk.opacity(if time > 0.94 {
                (1. - time) / 0.06
            } else {
                (time / 0.06).min(1.)
            })
        };
        let stage = if reduced_motion {
            scene(div(), 0.875).into_any_element()
        } else {
            div()
                .with_animation(
                    "building-task",
                    Animation::new(Duration::from_millis(4400))
                        .repeat()
                        .with_max_fps(crate::power::idle_fps()),
                    scene,
                )
                .into_any_element()
        };
        h_flex().w_full().justify_center().py_4().child(stage)
    }

    pub(super) fn miniature(self, phase: f32) -> Div {
        let mut portrait = self.portrait(None);
        portrait.pose.lift = 10. * phase;
        portrait.pose.look_up = 4. * phase;
        portrait.render(15.)
    }

    pub(super) fn name(self) -> String {
        format!("{:?}", self.character)
    }

    pub(super) fn greeting(self, phase: f32) -> Portrait {
        let mut pose = self.character.pose(phase, 1., false);
        // A small hop and a softer landing, inside the fixed button bounds.
        let wave = std::f32::consts::PI * phase;
        pose.lift = 0.35 * pose.lift + 6. * wave.sin().powi(2) * (1.5 * wave).sin();
        Portrait { face: self, pose }
    }

    pub(super) fn portrait(self, motion: Option<Motion>) -> Portrait {
        Portrait {
            face: self,
            pose: motion
                .map(|motion| {
                    self.character
                        .pose(motion.phase, motion.direction, motion.blink)
                })
                .unwrap_or_default(),
        }
    }
}

impl Portrait {
    pub(super) fn label(&self, work: &Work) -> String {
        format!(
            "Show {} · {:?} · {}",
            work.title,
            self.face.character,
            work.status.label()
        )
    }

    pub(super) fn render(self, width: f32) -> Div {
        self.render_tinted(width, false)
    }

    pub(super) fn render_tinted(self, width: f32, busy: bool) -> Div {
        let Self { face, pose } = self;
        let scale = width / 120.;
        let color = if busy {
            0x92969c
        } else {
            ui::BRAINZ_TAB_COLORS
                .iter()
                .find(|(name, _)| *name == face.color)
                .map_or(
                    if face.color == "Yellow" {
                        0xffd72e
                    } else if face.color == "Orange" {
                        0xf0572a
                    } else {
                        0x9aa5b1
                    },
                    |(_, color)| *color,
                )
        };
        let oval = |x: f32, y: f32, w: f32, h: f32, fill: u32| {
            div()
                .absolute()
                .left(px(x * scale))
                .top(px((y - pose.lift) * scale))
                .w(px(w * scale))
                .h(px(h * scale))
                .rounded_full()
                .bg(gpui::rgb(fill))
        };
        let eye = |x: f32, lid: f32| {
            let height = 20. - 15. * lid;
            oval(
                x + pose.glance,
                face.eye_y + 10. - height / 2. - pose.look_up,
                11.,
                height,
                if face.color == "Black" {
                    0xf3f0e8
                } else {
                    0x2b2b2b
                },
            )
        };
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(100. * scale))
            .child(
                gpui::svg()
                    .absolute()
                    .top(px(-pose.lift * scale))
                    .size_full()
                    .path(face.body)
                    .text_color(gpui::rgb(color)),
            )
            .child(oval(38., face.eye_y - 19., 19., 9., 0xfff9e6).opacity(0.56))
            .child(eye(39., pose.left_lid))
            .child(eye(70., pose.right_lid))
            .children([25., 80.].map(|x| {
                oval(
                    x,
                    face.eye_y + 19.,
                    15.,
                    7. + 3. * pose.blush,
                    if busy { 0x686d74 } else { 0xf17970 },
                )
                .opacity(0.6 + 0.4 * pose.blush)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Status::*;

    fn snapshot(items: &[(u128, Status)]) -> DotInbox {
        let updated_at = chrono::Utc::now();
        let items: Vec<_> = items
            .iter()
            .map(|(id, status)| {
                serde_json::json!({
                    "id":Uuid::from_u128(*id), "title":format!("Job {id}"), "status":status,
                    "milestone":"Reviewing", "updated_at":updated_at,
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
    fn gestures_are_distinct_and_settle_back_to_the_same_resting_face() {
        let mut poses = Vec::new();
        for face in FACES {
            let at = |phase, blink| {
                face.portrait(Some(Motion {
                    id: Uuid::nil(),
                    phase,
                    direction: 1.,
                    blink,
                }))
                .pose
            };
            let rest = face.portrait(None).pose;
            assert_eq!(face.greeting(0.).pose, rest);
            assert!(face.greeting(1.).pose.lift.abs() < 0.001);
            assert!(face.greeting(0.4).pose.lift > 0.);
            for frame in 0..=60 {
                assert!(face.greeting(frame as f32 / 60.).pose.lift.abs() < 9.);
            }
            for blink in [true, false] {
                assert_eq!(at(0., blink), rest);
                assert_eq!(at(1., blink), rest);
            }
            assert_eq!(at(0.45, true).left_lid, 1.);
            let gesture = at(0.4, false);
            assert_ne!(gesture, rest);
            assert!(!poses.contains(&gesture));
            poses.push(gesture);
        }
    }

    #[test]
    fn chosen_artwork_survives_the_transition_to_a_result() {
        let mut inbox = snapshot(&[(1, Working)]);
        let mut faces = Faces::default();
        let id = Uuid::from_u128(1);
        let choice = quick_capture::AvatarLook::choices()[0].artwork();
        for status in [Working, Ready] {
            let work = inbox.items.first_mut().expect("worker");
            work.lead = Some(Role::Brainz);
            work.status = status;
            work.task_avatar = Some((choice.0.into(), choice.1.into()));
            faces.update(Path::new("brain"), &inbox);
            let face = faces.result_face(id);
            assert_eq!((face.body, face.color), choice);
        }
    }

    #[test]
    fn the_same_specialist_keeps_its_portrait_across_slots_and_connector_prompts() {
        let mut inbox = snapshot(&[(1, Queued)]);
        let mut faces = Faces::default();
        let root = Path::new("brain");
        let id = Uuid::from_u128(1);
        let mut shapes = HashSet::new();
        let mut colors = HashSet::new();
        for role in Role::ALL {
            let face = role.face();
            assert!(shapes.insert(face.body));
            assert!(colors.insert(face.color));
            for (status, slot) in [
                (Queued, None),
                (Working, Some(1)),
                (NeedsYou, Some(1)),
                (Working, Some(2)),
                (Ready, Some(2)),
            ] {
                let work = inbox.items.first_mut().expect("worker");
                work.lead = Some(role);
                work.worker = Some("Codex · example".into());
                work.status = status;
                work.worker_slot = slot;
                work.meeting = Some(codex_work::meeting::task_ref(work));
                faces.update(root, &inbox);
                assert_eq!(faces.get(id).map(|face| face.body), Some(face.body));
                assert_eq!(faces.result_face(id).color, face.color);
            }
        }
        assert_eq!(named_role("Strategy + Coding"), Some(Role::Strategy));
        assert_eq!(named_role("Research"), Some(Role::Strategy));
        assert_eq!(named_role("Actions"), Some(Role::Brainz));
        assert_eq!(named_role("You"), None);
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
        assert_eq!(faces.result_face(Uuid::from_u128(2)).body, FACES[1].body);
        faces.update(root, &snapshot(&[(2, Working), (6, Working)]));
        assert_eq!(faces.position(Uuid::from_u128(6)), 1);
        assert_eq!(faces.position(Uuid::from_u128(2)), 0);
        faces.update(Path::new("two"), &snapshot(&[(6, Working)]));
        assert_eq!(faces.position(Uuid::from_u128(6)), 0);
        assert!(faces.get(Uuid::from_u128(2)).is_none());
        assert!(faces.completed.is_empty());
    }

    #[gpui::test]
    fn one_click_persists_followups_and_suggestions_open_for_review(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_reduce_motion(true);
        });
        let directory = tempfile::tempdir().expect("test folder");
        let suggestion = NextStep {
            title: "Message Sam".into(),
            why: "Confirm pilot date".into(),
            button: "Draft",
            key: "loop:pilot".into(),
            action: StepAction::Claude {
                prompt: "Draft a short Slack message to Sam about the pilot.".into(),
            },
        };
        let (menu, cx) = cx.add_window_view(|window, cx| {
            MenuView::new(
                None,
                vec![],
                vec![],
                vec![suggestion],
                directory.path().into(),
                false,
                false,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(MENU_WIDTH, MENU_HEIGHT));
        cx.run_until_parked();
        let root = menu.update(cx, |menu, cx| {
            let mut inbox = snapshot(&[]);
            inbox.supports_prep = true;
            menu.dot_inbox = Some(inbox);
            menu.dot_online = true;
            menu.background_edit = true;
            cx.notify();
            menu.dot_root.clone()
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("project-settings").is_some());
        for (name, prep, followups) in [
            ("Meeting follow-ups", true, true),
            ("Auto-prep", false, true),
            ("Meeting follow-ups", false, false),
        ] {
            let toggle = cx.debug_bounds(name).expect("visible switch");
            cx.simulate_click(toggle.center(), Default::default());
            cx.run_until_parked();
            let saved = proactive::Settings::load(&root).expect("saved preferences");
            assert_eq!((saved.prep, saved.followups), (prep, followups));
        }
        menu.update(cx, |menu, cx| {
            menu.background_edit = false;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("project-settings").is_none());
        let suggestion = cx
            .debug_bounds("suggested-task-0")
            .expect("suggestion in Crew");
        cx.simulate_click(suggestion.center(), Default::default());
        cx.run_until_parked();
        menu.read_with(cx, |menu, cx| {
            assert!(menu.composing);
            assert!(
                menu.dot_editor
                    .read(cx)
                    .text(cx)
                    .contains("Slack message to Sam")
            );
            assert!(!menu.dot_submitting);
            assert!(!root.join("tasks.json").exists());
        });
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
                (7, Ready),
            ]);
            cx.default_global::<MenuState>()
                .worker_faces
                .update(&menu.dot_root, &inbox);
            menu.dot_inbox = Some(inbox);
            menu.dot_online = true;
            cx.notify();
        });
        cx.run_until_parked();
        menu.read_with(cx, |menu, cx| assert_eq!(menu.idle_workers(cx).count(), 0));
        assert!(cx.debug_bounds("work-view").is_none());
        let first_card = cx.debug_bounds("worker-card-0").expect("visible on open");
        let queued = cx.debug_bounds("worker-card-5").expect("queued task");
        let ready = cx.debug_bounds("ready-card-0").expect("completed task");
        assert_eq!(first_card.top(), queued.top());
        assert_eq!(first_card.top(), ready.top());
        assert!(queued.left() > MENU_WIDTH && ready.left() > queued.right());
        assert!(cx.debug_bounds("recent-0").is_none());
        let composer = cx.debug_bounds("avatar-composer").expect("pinned input");
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: first_card.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(-60.), px(-2.))),
            touch_phase: gpui::TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        let moved = cx.debug_bounds("worker-card-0").expect("scrolled task");
        assert!(moved.left() < first_card.left());
        assert_eq!(moved.top(), first_card.top());
        assert_eq!(cx.debug_bounds("avatar-composer"), Some(composer));
        let plus = cx
            .debug_bounds("queue-task-plus")
            .expect("queue while full");
        assert!(plus.right() <= MENU_WIDTH);
        cx.simulate_click(plus.center(), Default::default());
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            assert!(menu.composing);
            assert!(menu.requested_slot.is_none());
            menu.composing = false;
            menu.dot_expanded = false;
            cx.notify();
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("crew-portrait-0").expect("first worker");
        let last = cx.debug_bounds("crew-portrait-4").expect("last worker");
        cx.update(|window, cx| {
            window.simulate_mouse_move(first.center(), cx);
            assert_eq!(menu.read(cx).hovered_crew, None);
            cx.set_reduce_motion(false);
            window.simulate_mouse_move(last.center(), cx);
            assert_eq!(menu.read(cx).hovered_crew, Some(4));
            window.simulate_mouse_move(first.center(), cx);
            assert_eq!(menu.read(cx).hovered_crew, Some(0));
            window.simulate_mouse_move(gpui::point(px(1.), px(1.)), cx);
            assert_eq!(menu.read(cx).hovered_crew, None);
            cx.set_reduce_motion(true);
        });
        assert_eq!(cx.debug_bounds("crew-portrait-4"), Some(last));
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
        // Expanding the bottom-anchored flyout can move the Crew row.
        let first = cx
            .debug_bounds("crew-portrait-0")
            .expect("expanded first worker");
        cx.simulate_click(first.center(), Default::default());
        cx.run_until_parked();
        menu.read_with(cx, |menu, _| {
            assert_eq!(menu.selected_worker, Some(Uuid::from_u128(1)))
        });
        let card = cx.debug_bounds("worker-card-0").expect("first task");
        assert!(
            card.left() >= px(0.) && card.right() <= MENU_WIDTH,
            "{card:?}"
        );
        menu.read_with(cx, |menu, cx| assert_eq!(menu.idle_workers(cx).count(), 0));
        cx.update(|_, cx| cx.set_reduce_motion(false));
        menu.read_with(cx, |menu, cx| {
            assert_eq!(
                menu.idle_workers(cx).collect::<Vec<_>>(),
                [Uuid::from_u128(1), Uuid::from_u128(2)]
            )
        });
        menu.update(cx, |menu, cx| {
            menu.projects.selected = Some("brainz".into());
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("crew-idle-0").is_some());
        assert!(cx.debug_bounds("crew-portrait-1").is_some());
        assert!(cx.debug_bounds("crew-idle-4").is_some());
        menu.read_with(cx, |menu, cx| {
            assert_eq!(
                menu.idle_workers(cx).collect::<Vec<_>>(),
                [Uuid::from_u128(2)]
            )
        });
        menu.update(cx, |menu, cx| {
            cx.set_reduce_motion(true);
            let mut inbox = snapshot(&[(1, Ready), (2, Ready), (3, Ready)]);
            menu.projects.pins = crate::avatar_projects::Projects::examples();
            let brief = inbox.items.first_mut().expect("ready brief");
            brief.project_id = None;
            brief.title = "Brief · Team kickoff".into();
            assert_eq!(menu.project_name(brief), "Meeting brief");
            brief.project_id = Some("growth".into());
            assert_eq!(menu.project_name(brief), "Growth");
            cx.default_global::<MenuState>()
                .worker_faces
                .update(&menu.dot_root, &inbox);
            menu.projects.selected = None;
            menu.dot_inbox = Some(inbox);
            cx.notify();
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("ready-card-0").expect("first result");
        let second = cx.debug_bounds("ready-card-1").expect("second result");
        assert_eq!(first.size, second.size);
        assert!(second.right() <= MENU_WIDTH);
        // Card actions only appear while the pointer is on the card.
        let trash = point(first.right() - px(16.), first.bottom() - px(16.));
        cx.simulate_mouse_move(trash, None, Default::default());
        cx.run_until_parked();
        cx.simulate_click(trash, Default::default());
        cx.run_until_parked();
        menu.read_with(cx, |menu, _| {
            assert_eq!(
                menu.delete_ready.map(|(id, _)| id),
                Some(Uuid::from_u128(1))
            );
            assert!(menu.assigning_project.is_none());
        });
        let confirming = cx.debug_bounds("ready-card-0").expect("confirmation");
        cx.simulate_click(
            point(confirming.left() + px(22.), confirming.bottom() - px(14.)),
            Default::default(),
        );
        cx.run_until_parked();
        menu.read_with(cx, |menu, _| {
            assert!(menu.delete_ready.is_none());
            assert_eq!(
                menu.dot_inbox.as_ref().map(|inbox| inbox.items.len()),
                Some(3)
            );
        });
        cx.simulate_click(
            point(first.right() - px(38.), first.bottom() - px(16.)),
            Default::default(),
        );
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            assert_eq!(menu.assigning_project, Some(Uuid::from_u128(1)));
            menu.assigning_project = None;
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: second.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(-32.), px(-3.))),
            touch_phase: gpui::TouchPhase::Started,
            ..Default::default()
        });
        let moved = cx.debug_bounds("ready-card-1").expect("scrolled result");
        assert!(
            moved.origin.x < second.origin.x,
            "expected movement {first:?} {second:?} to {moved:?}"
        );
        assert_eq!(moved.origin.y, second.origin.y);
        // Idle capacity no longer competes with the private role picker.
        assert!(cx.debug_bounds("crew-idle-1").is_none());
        assert!(cx.debug_bounds("choose-role").is_none());
        let avatar = cx.debug_bounds("ask-avatar").expect("avatar");
        let prompt = cx.debug_bounds("ask-prompt").expect("prompt");
        let add = cx.debug_bounds("ask-add").expect("attach");
        let send = cx.debug_bounds("ask-send").expect("send");
        assert!(prompt.bottom() <= add.top() && prompt.bottom() <= send.top());
        assert!(add.right() <= avatar.left() && avatar.right() < send.left());
        assert!(prompt.left() < add.right() && prompt.right() > send.left());
        assert!((add.center().y - send.center().y).abs() <= px(1.));
        cx.simulate_click(prompt.center(), Default::default());
        cx.simulate_keystrokes("p l a n");
        for (prompt, selector) in [
            ("meeting agenda", "specialist-Meetings"),
            ("debug code", "specialist-Coding"),
            ("roadmap", "specialist-Strategy"),
            ("plan", "specialist-Brainz"),
        ] {
            menu.update_in(cx, |menu, window, cx| {
                menu.editor
                    .update(cx, |editor, cx| editor.set_text(prompt, window, cx));
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds(selector).is_some(), "{prompt}");
        }
        menu.update(cx, |menu, cx| {
            assert_eq!(menu.requested_slot, None);
            assert_eq!(menu.editor.read(cx).text(cx), "plan");
            assert_eq!(
                menu.command.plan("prioritize a roadmap").lead,
                codex_work::specialists::Role::Strategy
            );
            menu.dot_online = false;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("crew-portrait-1").is_none());
        assert!(cx.debug_bounds("crew-idle-1").is_none());
        menu.read_with(cx, |menu, cx| assert_eq!(menu.idle_workers(cx).count(), 0));
    }
}
