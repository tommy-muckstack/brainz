//! Brainz: quick capture. Control-Option-N anywhere on the Mac opens a small
//! box over every app; Enter adds the thought to the brain's `Inbox.md` under
//! today's date. The shortcut is a Carbon hot key, so it works while Brainz is
//! in the background, and the box is a non-activating panel, so capturing
//! does not bring Brainz's windows forward.

use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Local};

const INBOX: &str = "Inbox.md";

gpui::actions!(
    brainz_capture,
    [
        /// Opens the quick capture box, which saves a thought to Inbox.md.
        QuickCapture
    ]
);

/// Adds `text` to the inbox under a `## <date>` heading, creating the file or
/// the day's heading when needed. Other days' entries are left as they are.
fn append_capture(existing: &str, text: &str, now: DateTime<Local>) -> String {
    let heading = format!("## {}", now.format("%Y-%m-%d"));
    let line = format!(
        "- {} · {}",
        text.split_whitespace().collect::<Vec<_>>().join(" "),
        now.format("%-I:%M %p")
    );
    let mut note = if existing.trim().is_empty() {
        "# Inbox\n".to_owned()
    } else {
        existing.trim_end().to_owned() + "\n"
    };
    let found = note
        .lines()
        .collect::<Vec<_>>()
        .iter()
        .rposition(|existing| existing.trim_end() == heading);
    match found {
        Some(index) => {
            // The day's list ends at the next heading or the end of the file.
            let lines: Vec<&str> = note.lines().collect();
            let end = lines[index + 1..]
                .iter()
                .position(|line| line.starts_with('#'))
                .map_or(lines.len(), |offset| index + 1 + offset);
            let mut insert_at = end;
            while insert_at > index + 1 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            let mut updated: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
            updated.insert(insert_at, line);
            note = updated.join("\n") + "\n";
        }
        None => {
            note.push('\n');
            note.push_str(&heading);
            note.push_str("\n\n");
            note.push_str(&line);
            note.push('\n');
        }
    }
    note
}

pub(crate) fn save_capture(brain: &Path, text: &str) -> Result<()> {
    let path = brain.join(INBOX);
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    std::fs::write(&path, append_capture(&existing, text, Local::now()))?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn init(cx: &mut gpui::App) {
    native::init(cx);
}

#[cfg(not(target_os = "macos"))]
pub fn init(_: &mut gpui::App) {}

/// Whether the floating avatar is switched on.
#[cfg(target_os = "macos")]
pub fn avatar_enabled() -> bool {
    native::avatar_enabled()
}

#[cfg(not(target_os = "macos"))]
pub fn avatar_enabled() -> bool {
    false
}

/// A meeting is a minute away: a short chime, and the avatar shakes once.
#[cfg(target_os = "macos")]
pub fn alert_avatar(cx: &mut gpui::App) {
    native::alert_avatar(cx);
}

#[cfg(not(target_os = "macos"))]
pub fn alert_avatar(_: &mut gpui::App) {}

/// A moment the avatar reacts to with its face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reaction {
    /// Glances towards something, each axis from -1 to 1 (negative x is
    /// left, negative y is up), as when a card appears beside it.
    LookAt(f32, f32),
    /// Looks straight at you with raised brows, as a meeting starts.
    Greet,
    /// A happy squint and a little hop, as a to-do is added or done.
    Cheer,
    /// A quick wink, as a capture is saved.
    Wink,
    /// The arm reaches out and a puff marks a sticky popping in.
    PopIn,
    /// The arm reaches out and a puff marks a sticky going away.
    PopOut,
    /// A crouch and a happy hop as the menu springs out, glancing towards
    /// it, each axis from -1 to 1.
    Toss(f32, f32),
    /// Puffs up, swallows the menu back down with eyes shut, and jiggles.
    Gulp,
    /// Shaken by a sudden flick of the pointer: wobbles, bounces twice and
    /// glances the way it went, each axis from -1 to 1.
    Jiggle(f32, f32),
}

/// How long the arm takes to reach out to a sticky. A new sticky's window opens
/// as the puff lands, right after this.
pub const ARM_REACH: std::time::Duration = std::time::Duration::from_millis(350);
/// How long the puff plays once the arm is out.
pub const ARM_PUFF: std::time::Duration = std::time::Duration::from_millis(300);
/// How long the arm takes to draw back after the puff.
pub const ARM_RETRACT: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(target_os = "macos")]
pub fn react(cx: &mut gpui::App, reaction: Reaction) {
    native::react(cx, reaction);
}

#[cfg(not(target_os = "macos"))]
pub fn react(_: &mut gpui::App, _: Reaction) {}

/// Redraws the avatar, e.g. when its "for you" dot should change.
#[cfg(target_os = "macos")]
pub fn refresh_avatar(cx: &mut gpui::App) {
    native::refresh_avatar(cx);
}

#[cfg(not(target_os = "macos"))]
pub fn refresh_avatar(_: &mut gpui::App) {}

/// The color the avatar is drawn in, as RGB, for things that match it.
#[cfg(target_os = "macos")]
pub fn avatar_swatch() -> u32 {
    native::avatar_swatch()
}

/// Whether the avatar is on screen right now.
#[cfg(target_os = "macos")]
pub fn avatar_showing(cx: &gpui::App) -> bool {
    native::avatar_showing(cx)
}

/// Shows or hides the floating avatar and remembers the choice.
#[cfg(target_os = "macos")]
pub fn toggle_avatar(cx: &mut gpui::App) {
    native::toggle_avatar(cx);
}

#[cfg(not(target_os = "macos"))]
pub fn toggle_avatar(_: &mut gpui::App) {}

#[cfg(target_os = "macos")]
pub(crate) use native::{AvatarLook, current_look, register_layout_key};

#[cfg(target_os = "macos")]
mod native {
    use std::{ffi::c_void, sync::OnceLock};

    use editor::Editor;
    use std::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        time::{Duration, Instant},
    };

    use gpui::{
        Animation, AnimationExt as _, App, AppContext as _, Bounds, Entity, FocusHandle, Focusable,
        Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Size,
        Transformation, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, point,
        px, rgb, size, svg,
    };
    use ui::prelude::*;
    use util::ResultExt as _;
    use workspace::Workspace;

    type OsStatus = i32;
    type EventRef = *mut c_void;

    #[repr(C)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: extern "C" fn(*mut c_void, EventRef, *mut c_void) -> OsStatus,
            type_count: u32,
            types: *const EventTypeSpec,
            user_data: *mut c_void,
            handler_ref: *mut *mut c_void,
        ) -> OsStatus;
        fn GetEventParameter(
            event: EventRef,
            name: u32,
            kind: u32,
            actual: *mut u32,
            size: u32,
            used: *mut u32,
            value: *mut c_void,
        ) -> OsStatus;
        fn UnregisterEventHotKey(key: *mut c_void) -> OsStatus;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            id: EventHotKeyId,
            target: *mut c_void,
            options: u32,
            hot_key_ref: *mut *mut c_void,
        ) -> OsStatus;
    }

    const KEYBOARD_EVENTS: u32 = u32::from_be_bytes(*b"keyb");
    const HOT_KEY_PRESSED: u32 = 5;
    const COMMAND_KEY: u32 = 1 << 8;
    const SHIFT_KEY: u32 = 1 << 9;
    const OPTION_KEY: u32 = 1 << 11;
    const CONTROL_KEY: u32 = 1 << 12;
    const N_KEY: u32 = 0x2D;
    const SIGNATURE: u32 = u32::from_be_bytes(*b"BrnZ");

    use crate::capture_menu::native_capture::{self, Kind};
    static PRESSED: OnceLock<smol::channel::Sender<u32>> = OnceLock::new();
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Shortcut {
        Inbox,
        Capture(Kind),
        Flyout,
    }

    const SHORTCUTS: [(u32, u32, Shortcut); 5] = [
        (N_KEY, CONTROL_KEY | OPTION_KEY, Shortcut::Inbox),
        (
            0x01,
            COMMAND_KEY | SHIFT_KEY,
            Shortcut::Capture(Kind::Screenshot),
        ),
        (
            0x09,
            CONTROL_KEY | OPTION_KEY,
            Shortcut::Capture(Kind::Video),
        ),
        (
            0x2E,
            CONTROL_KEY | OPTION_KEY,
            Shortcut::Capture(Kind::Meeting),
        ),
        (0x31, OPTION_KEY, Shortcut::Flyout),
    ];

    #[test]
    fn option_space_only_toggles_the_flyout() {
        assert!(SHORTCUTS.contains(&(0x31, OPTION_KEY, Shortcut::Flyout)));
        for (index, (key, modifiers, _)) in SHORTCUTS.iter().enumerate() {
            assert!(
                !SHORTCUTS[..index]
                    .iter()
                    .any(|(other, flags, _)| other == key && flags == modifiers)
            );
        }
    }

    thread_local! {
        static LAYOUT_KEYS: std::cell::RefCell<std::collections::BTreeMap<u32, (*mut c_void, u32, u32)>> =
            const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }

    fn reserved(key: u32, modifiers: u32) -> bool {
        SHORTCUTS
            .iter()
            .any(|&(code, flags, _)| (key, modifiers) == (code, flags))
            || (key == 0x06 && modifiers == COMMAND_KEY)
    }

    pub(crate) extern "C" fn register_layout_key(id: u32, key: u32, modifiers: u32) -> bool {
        let Some(id) = crate::desktop::FIRST_KEY.checked_add(id) else {
            return false;
        };
        if key != u32::MAX
            && (key > 127
                || reserved(key, modifiers)
                || modifiers & (COMMAND_KEY | CONTROL_KEY | OPTION_KEY) == 0)
        {
            return false;
        }
        LAYOUT_KEYS.with_borrow_mut(|keys| {
            let mut replacement = std::ptr::null_mut();
            if key != u32::MAX {
                if let Some((&owner, _)) = keys
                    .iter()
                    .find(|(_, (_, code, flags))| *code == key && *flags == modifiers)
                {
                    return owner == id;
                }
                // SAFETY: register on Carbon's main thread using the same owner as capture.
                if unsafe {
                    RegisterEventHotKey(
                        key,
                        modifiers,
                        EventHotKeyId {
                            signature: SIGNATURE,
                            id,
                        },
                        GetApplicationEventTarget(),
                        1,
                        &mut replacement,
                    )
                } != 0
                {
                    return false;
                }
            }
            if let Some(&(old, _, _)) = keys.get(&id) {
                // SAFETY: these handles come from successful calls above and are removed once.
                if unsafe { UnregisterEventHotKey(old) } != 0 {
                    if !replacement.is_null() && unsafe { UnregisterEventHotKey(replacement) } != 0
                    {
                        log::error!("Failed to release replacement window shortcut");
                    }
                    return false;
                }
            }
            keys.remove(&id);
            if !replacement.is_null() {
                keys.insert(id, (replacement, key, modifiers));
            }
            true
        })
    }

    #[test]
    fn window_keys_leave_existing_commands_alone() {
        for (key, flags, _) in SHORTCUTS {
            assert!(reserved(key, flags));
        }
        assert!(reserved(0x06, COMMAND_KEY));
        assert!(!reserved(0x7b, OPTION_KEY | CONTROL_KEY));
    }

    fn toggle_flyout(cx: &mut App) {
        let (anchor, display) = flyout_anchor(cx);
        crate::capture_menu::toggle(anchor, display, cx);
    }

    fn flyout_anchor(cx: &mut App) -> (Bounds<Pixels>, Option<gpui::DisplayId>) {
        let placement = avatar_window(cx).and_then(|avatar| {
            avatar
                .update(cx, |_, window, cx| {
                    (
                        window.bounds(),
                        window.display(cx).map(|display| display.id()),
                    )
                })
                .log_err()
        });
        // The shortcut is also available when the floating avatar is hidden.
        let (anchor, display) = placement.unwrap_or_else(|| {
            let width = cx
                .primary_display()
                .map_or(px(0.), |screen| screen.bounds().size.width);
            (
                Bounds::new(point(width, px(30.)), size(px(0.), px(0.))),
                None,
            )
        });
        (anchor, display)
    }

    extern "C" fn on_hot_key(_: *mut c_void, event: EventRef, _: *mut c_void) -> OsStatus {
        let mut key = EventHotKeyId {
            signature: 0,
            id: 0,
        };
        // SAFETY: Carbon supplies the event for this callback. The output
        // size and repr(C) layout match its EventHotKeyID parameter.
        let status = unsafe {
            GetEventParameter(
                event,
                u32::from_be_bytes(*b"----"),
                u32::from_be_bytes(*b"hkid"),
                std::ptr::null_mut(),
                std::mem::size_of::<EventHotKeyId>() as u32,
                std::ptr::null_mut(),
                (&raw mut key).cast(),
            )
        };
        if status != 0 || key.signature != SIGNATURE {
            return -9874;
        }
        if let Some(sender) = PRESSED.get() {
            if sender.try_send(key.id).is_err() {
                return -9874;
            }
        }
        0
    }

    pub(super) fn init(cx: &mut App) {
        cx.on_action(|_: &super::QuickCapture, cx| open(cx));
        AVATAR_HIDDEN.store(avatar_off_file().exists(), Ordering::Relaxed);
        // Saved by name, so the choice survives the palette being reordered.
        STANDARD_PALETTE.load();
        WRENCH_PALETTE.load();
        PACMAN_PALETTE.load();
        if let Some(saved) = std::fs::read_to_string(avatar_shape_file())
            .ok()
            .and_then(|saved| {
                AVATAR_SHAPES
                    .iter()
                    .position(|shape| shape.name == saved.trim())
            })
        {
            AVATAR_SHAPE.store(saved, Ordering::Relaxed);
        }

        // The avatar lives only while a workspace window does: a lone
        // floating panel would count as an open window, so closing the last
        // real window would neither quit Brainz nor let the Dock reopen it.
        cx.observe_new(|_: &mut Workspace, _, cx| cx.defer(show_avatar))
            .detach();
        cx.on_window_closed(|cx, _| {
            let only_capture_windows_remain = cx.windows().into_iter().all(|window| {
                window.downcast::<AvatarView>().is_some()
                    || window.downcast::<CaptureView>().is_some()
                    || crate::capture_menu::owns(window)
            });
            if only_capture_windows_remain {
                hide_avatar(cx);
            }
        })
        .detach();
        crate::capture_menu::init(avatar_window, cx);
        crate::capture_menu::quick_actions::install(flyout_anchor, cx);
        crate::desktop::dispatch(crate::desktop::INIT, &[]);
        crate::desktop::sync_font(cx);
        let (sender, receiver) = smol::channel::bounded(1);
        if PRESSED.set(sender).is_err() {
            return;
        }
        let types = [EventTypeSpec {
            event_class: KEYBOARD_EVENTS,
            event_kind: HOT_KEY_PRESSED,
        }];
        // SAFETY: Carbon calls `on_hot_key` on the main thread for the
        // lifetime of the app; the handler and hot key are never removed.
        let registered = unsafe {
            let target = GetApplicationEventTarget();
            let mut handler = std::ptr::null_mut();
            InstallEventHandler(
                target,
                on_hot_key,
                1,
                types.as_ptr(),
                std::ptr::null_mut(),
                &mut handler,
            ) == 0
        };
        if !registered {
            log::warn!("brainz: global shortcuts unavailable");
            return;
        }
        for (index, (key_code, modifiers, shortcut)) in SHORTCUTS.into_iter().enumerate() {
            let mut hot_key = std::ptr::null_mut();
            // SAFETY: Carbon owns each registered shortcut for the lifetime of the app.
            let status = unsafe {
                RegisterEventHotKey(
                    key_code,
                    modifiers,
                    EventHotKeyId {
                        signature: SIGNATURE,
                        id: index as u32,
                    },
                    GetApplicationEventTarget(),
                    0,
                    &mut hot_key,
                )
            };
            if status != 0 {
                if let Shortcut::Capture(kind) = shortcut {
                    native_capture::shortcut_unavailable(kind, cx);
                }
                log::warn!("brainz: shortcut {shortcut:?} could not be registered");
            }
        }
        cx.spawn(async move |cx| {
            while let Ok(index) = receiver.recv().await {
                cx.update(|cx| match SHORTCUTS.get(index as usize) {
                    Some((_, _, Shortcut::Capture(kind))) => native_capture::trigger(*kind, cx),
                    Some((_, _, Shortcut::Inbox)) => open(cx),
                    Some((_, _, Shortcut::Flyout)) => toggle_flyout(cx),
                    None if index >= crate::desktop::FIRST_KEY => {
                        crate::desktop::sync_font(cx);
                        crate::desktop::dispatch(index, &[]);
                    }
                    None => {}
                });
            }
        })
        .detach();
    }

    fn open(cx: &mut App) {
        let Some(brain) =
            crate::github_sync::state(cx).and_then(|state| state.read(cx).repo().cloned())
        else {
            return;
        };
        if let Some(existing) = cx
            .windows()
            .into_iter()
            .find_map(|window| window.downcast::<CaptureView>())
        {
            existing
                .update(cx, |view, window, cx| {
                    crate::capture_menu::focus_input_panel(view.editor.focus_handle(cx), window, cx)
                })
                .log_err();
            return;
        }
        let Some(display) = cx.primary_display() else {
            return;
        };
        let size = Size {
            width: px(560.),
            height: px(64.),
        };
        let screen = display.bounds();
        let bounds = Bounds {
            origin: point(
                screen.origin.x + (screen.size.width - size.width) / 2.,
                screen.origin.y + screen.size.height * 0.28,
            ),
            size,
        };
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: true,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: false,
                display_id: Some(display.id()),
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| CaptureView::new(brain, window, cx));
                crate::capture_menu::focus_input_panel(
                    view.read(cx).editor.focus_handle(cx),
                    window,
                    cx,
                );
                view
            },
        )
        .log_err();
    }

    const AVATAR_WINDOW: Size<Pixels> = Size {
        width: px(96.),
        // Room above the character for its jump, and below it for the
        // shape and color palette.
        height: px(144.),
    };
    const AVATAR_MARGIN: Pixels = px(28.);
    const AVATAR_SHAKE: Duration = Duration::from_millis(1400);
    const AVATAR_TRICK_EVERY: Duration = Duration::from_secs(40);
    const AVATAR_TRICK: Duration = Duration::from_millis(1300);
    const ALERT_SOUND: &str = "/System/Library/Sounds/Glass.aiff";
    /// Movement past this turns a press on the avatar into a drag.
    const AVATAR_DRAG_DISTANCE: Pixels = px(4.);
    /// One pass through the idle routine: a blink every four seconds or so,
    /// with glances around the room, brow lifts, a wink and a happy squint
    /// in between.
    const AVATAR_LOOP: Duration = Duration::from_secs(32);
    const CURSOR_ACTIVE_POLL: Duration = Duration::from_millis(50);
    const CURSOR_IDLE_POLL: Duration = Duration::from_millis(400);
    /// How long after the pointer stops before the avatar checks less often.
    const CURSOR_SETTLE: Duration = Duration::from_secs(2);
    /// How far the eyes travel at a full glance, in points.
    const LOOK_X: f32 = 6.;
    const LOOK_Y: f32 = 3.5;
    /// How far a fully raised eyebrow lifts, in points.
    const BROW_LIFT: f32 = 4.;
    const AVATAR_COLORS: &[(&str, u32)] = ui::BRAINZ_TAB_COLORS;
    const AVATAR_INK: u32 = 0x2b2b2b;
    /// Features drawn on a body too dark for the usual ink.
    const AVATAR_LIGHT_INK: u32 = 0xf3f0e8;

    /// Switched from the status bar and remembered across launches.
    static AVATAR_HIDDEN: AtomicBool = AtomicBool::new(false);

    fn avatar_off_file() -> std::path::PathBuf {
        paths::data_dir().join("avatar-off")
    }

    pub(super) fn avatar_enabled() -> bool {
        !AVATAR_HIDDEN.load(Ordering::Relaxed)
    }

    pub(super) fn toggle_avatar(cx: &mut App) {
        let hide = avatar_enabled();
        AVATAR_HIDDEN.store(hide, Ordering::Relaxed);
        if hide {
            std::fs::write(avatar_off_file(), "").log_err();
            hide_avatar(cx);
        } else {
            if let Err(error) = std::fs::remove_file(avatar_off_file())
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("brainz: could not remember the avatar is on: {error}");
            }
            show_avatar(cx);
        }
    }

    // Wrench has its own color so trying it never overwrites the other shapes' saved tint.
    pub(super) struct AvatarPalette {
        pub file: &'static str,
        extra: Option<(&'static str, u32)>,
        selected: AtomicUsize,
    }

    static STANDARD_PALETTE: AvatarPalette = AvatarPalette {
        file: "avatar-color",
        extra: None,
        selected: AtomicUsize::new(usize::MAX),
    };
    static WRENCH_PALETTE: AvatarPalette = AvatarPalette {
        file: "avatar-wrench-color",
        extra: Some(("Orange", 0xf0572a)),
        selected: AtomicUsize::new(usize::MAX),
    };

    static PACMAN_PALETTE: AvatarPalette = AvatarPalette {
        file: "avatar-pacman-color",
        extra: Some(("Yellow", 0xffd72e)),
        selected: AtomicUsize::new(usize::MAX),
    };

    impl AvatarPalette {
        pub(super) fn swatches(&self) -> impl Iterator<Item = (&'static str, u32)> {
            AVATAR_COLORS.iter().copied().chain(self.extra)
        }

        pub(super) fn index_for(&self, saved: &str) -> usize {
            let default = self.extra.map_or("White", |(name, _)| name);
            self.swatches()
                .position(|(name, _)| name == saved.trim())
                .or_else(|| self.swatches().position(|(name, _)| name == default))
                .unwrap_or(0)
        }

        fn load(&self) {
            let saved = match std::fs::read_to_string(paths::data_dir().join(self.file)) {
                Ok(name) => name,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => {
                    log::warn!("brainz: could not read {}: {error}", self.file);
                    String::new()
                }
            };
            self.selected
                .store(self.index_for(&saved), Ordering::Relaxed);
        }
    }

    /// A body the avatar can wear: its name, its artwork on the 120 × 100
    /// grid, and where on that grid the light catches it.
    pub(super) struct Shape {
        pub name: &'static str,
        pub path: &'static str,
        pub shine: (f32, f32),
        pub palette: &'static AvatarPalette,
    }

    pub(super) static AVATAR_SHAPES: &[Shape] = &[
        Shape {
            name: "Cloud",
            path: "icons/brainz/avatar-body.svg",
            shine: (34., 26.),
            palette: &STANDARD_PALETTE,
        },
        Shape {
            name: "Gumdrop",
            path: "icons/brainz/avatar-gumdrop.svg",
            shine: (36., 26.),
            palette: &STANDARD_PALETTE,
        },
        Shape {
            name: "Ghost",
            path: "icons/brainz/avatar-ghost.svg",
            shine: (38., 24.),
            palette: &STANDARD_PALETTE,
        },
        Shape {
            name: "Cat",
            path: "icons/brainz/avatar-cat.svg",
            shine: (36., 40.),
            palette: &STANDARD_PALETTE,
        },
        Shape {
            name: "Wrench",
            path: "icons/brainz/avatar-wrench.svg",
            shine: (36., 21.),
            palette: &WRENCH_PALETTE,
        },
        Shape {
            name: "Pac-Man",
            path: "icons/brainz/avatar-pacman.svg",
            shine: (46., 23.),
            palette: &PACMAN_PALETTE,
        },
    ];

    static AVATAR_SHAPE: AtomicUsize = AtomicUsize::new(0);

    fn avatar_shape_file() -> std::path::PathBuf {
        paths::data_dir().join("avatar-shape")
    }

    fn avatar_shape() -> &'static Shape {
        &AVATAR_SHAPES[AVATAR_SHAPE
            .load(Ordering::Relaxed)
            .min(AVATAR_SHAPES.len() - 1)]
    }

    pub(super) fn avatar_swatch() -> u32 {
        let palette = avatar_shape().palette;
        palette
            .swatches()
            .nth(palette.selected.load(Ordering::Relaxed))
            .map_or(AVATAR_LIGHT_INK, |(_, color)| color)
    }

    #[derive(Clone, Copy)]
    pub(crate) struct AvatarLook {
        shape: &'static Shape,
        color: &'static str,
    }

    pub(crate) fn current_look() -> Option<AvatarLook> {
        let shape = avatar_shape();
        let (color, _) = shape
            .palette
            .swatches()
            .nth(shape.palette.selected.load(Ordering::Relaxed))?;
        Some(AvatarLook { shape, color })
    }

    impl AvatarLook {
        pub(crate) fn choices() -> Vec<Self> {
            use rand::seq::SliceRandom as _;
            let mut shapes = AVATAR_SHAPES.iter().collect::<Vec<_>>();
            let current = current_look().map(|look| look.color);
            let mut colors = AVATAR_COLORS
                .iter()
                .map(|(name, _)| *name)
                .filter(|name| Some(*name) != current)
                .collect::<Vec<_>>();
            let mut random = rand::rng();
            shapes.shuffle(&mut random);
            colors.shuffle(&mut random);
            shapes
                .into_iter()
                .zip(colors)
                .take(5)
                .map(|(shape, color)| Self { shape, color })
                .collect()
        }

        pub(crate) fn label(self) -> String {
            format!("{} {}", self.color, self.shape.name)
        }

        pub(crate) fn artwork(self) -> (&'static str, &'static str) {
            (self.shape.path, self.color)
        }

        pub(crate) fn restore(body: &str, color: &str) -> Option<Self> {
            let shape = AVATAR_SHAPES.iter().find(|shape| shape.path == body)?;
            let (color, _) = shape.palette.swatches().find(|(name, _)| *name == color)?;
            Some(Self { shape, color })
        }
    }

    pub(super) fn avatar_showing(cx: &App) -> bool {
        cx.windows()
            .into_iter()
            .any(|window| window.downcast::<AvatarView>().is_some())
    }

    fn show_avatar(cx: &mut App) {
        if AVATAR_HIDDEN.load(Ordering::Relaxed)
            || cx
                .windows()
                .into_iter()
                .any(|window| window.downcast::<AvatarView>().is_some())
        {
            return;
        }
        let Some(display) = cx.primary_display() else {
            return;
        };
        let screen = display.bounds();
        let bounds = Bounds {
            origin: point(
                screen.origin.x + screen.size.width - AVATAR_WINDOW.width - AVATAR_MARGIN,
                // The palette's extra room hangs below, so the character
                // sits where it always has.
                screen.origin.y + screen.size.height - AVATAR_WINDOW.height - AVATAR_MARGIN * 3.
                    + px(26.),
            ),
            size: AVATAR_WINDOW,
        };
        let opened = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    focus: false,
                    show: true,
                    kind: WindowKind::PopUp,
                    is_movable: true,
                    display_id: Some(display.id()),
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| AvatarView {
                        born: Instant::now(),
                        alerts: 0,
                        pressed_at: None,
                        dragged: false,
                        palette_open: false,
                        click_through: None,
                        _transparency: crate::capture_menu::keep_transparent(window, cx),
                        // The notice is a child window and moves with the avatar;
                        // this re-places it once the avatar settles, e.g. flipping
                        // it below the avatar near the top of the screen.
                        _moved: cx.observe_window_bounds(window, |_, _, cx| {
                            cx.defer(crate::capture_menu::sync_notice)
                        }),
                        reaction: None,
                        cursor: None,
                        _cursor: follow_cursor(window.window_handle(), cx),
                    })
                },
            )
            .log_err();
        if let Some(avatar) = opened {
            crate::capture_menu::native::dismiss_on_outside_press(
                avatar,
                false,
                AvatarView::close_palette,
                cx,
            );
        }
        cx.defer(crate::capture_menu::sync_notice);
        cx.defer(crate::sticky::sync);
    }

    pub(super) fn alert_avatar(cx: &mut App) {
        cx.background_spawn(async {
            smol::process::Command::new("/usr/bin/afplay")
                .arg(ALERT_SOUND)
                .status()
                .await
                .log_err();
        })
        .detach();
        for window in cx.windows() {
            if let Some(avatar) = window.downcast::<AvatarView>() {
                avatar
                    .update(cx, |avatar, _, cx| {
                        avatar.alerts += 1;
                        cx.notify();
                    })
                    .log_err();
            }
        }
    }

    pub(super) fn react(cx: &mut App, reaction: super::Reaction) {
        for window in cx.windows() {
            if let Some(avatar) = window.downcast::<AvatarView>() {
                avatar
                    .update(cx, |avatar, _, cx| {
                        avatar.reaction = Some((reaction, Instant::now()));
                        cx.notify();
                    })
                    .log_err();
            }
        }
    }

    pub(super) fn refresh_avatar(cx: &mut App) {
        for window in cx.windows() {
            if let Some(avatar) = window.downcast::<AvatarView>() {
                avatar.update(cx, |_, _, cx| cx.notify()).log_err();
            }
        }
    }

    /// The pointer within this distance of the avatar draws its eyes.
    const CURSOR_REACH: f32 = 360.;
    /// At this distance and beyond the eyes go as far as they can.
    const CURSOR_FULL: f32 = 140.;

    /// Where the eyes should look for a pointer this far from the avatar's
    /// centre, in points (y down); none when it is too far or right on it.
    pub(super) fn cursor_look(dx: f32, dy: f32) -> Option<(f32, f32)> {
        let distance = (dx * dx + dy * dy).sqrt();
        if !(12.0..CURSOR_REACH).contains(&distance) {
            return None;
        }
        let reach = (distance / CURSOR_FULL).min(1.);
        Some((dx / distance * reach, dy / distance * reach))
    }

    /// The body at rest, in window points: the character column is 84 wide
    /// and centred in the window, and the 78 × 65 body sits below the room
    /// kept for hops.
    const BODY_CENTER: (f32, f32) = (48., AVATAR_HOP + 4. + 32.5);
    const BODY_RADII: (f32, f32) = (37., 31.);

    /// Whether a point in the avatar window (from its top-left) is on the
    /// character's body, which is roughly an oval.
    pub(super) fn over_body(x: f32, y: f32) -> bool {
        let dx = (x - BODY_CENTER.0) / BODY_RADII.0;
        let dy = (y - BODY_CENTER.1) / BODY_RADII.1;
        dx * dx + dy * dy <= 1.
    }

    const BADGE_SIZE: f32 = 20.;
    const BADGE_TOP: f32 = AVATAR_HOP + 4.;
    const BADGE_RIGHT: f32 = 6.;

    pub(super) fn over_avatar(x: f32, y: f32, has_decisions: bool) -> bool {
        // The 84 pt character column is centered in a 96 pt window.
        let right = BODY_CENTER.0 + 42. - BADGE_RIGHT;
        over_body(x, y)
            || (has_decisions
                && (right - BADGE_SIZE..right).contains(&x)
                && (BADGE_TOP..BADGE_TOP + BADGE_SIZE).contains(&y))
    }

    const STRIP_TOP: f32 = 88.;
    const STRIP_HEIGHT: f32 = 25.;

    fn presence_width(working: usize) -> f32 {
        (working as f32 * 15. + 14.).clamp(36., 90.)
    }

    pub(super) fn over_presence(x: f32, y: f32, working: usize) -> bool {
        working > 0
            && (STRIP_TOP..STRIP_TOP + STRIP_HEIGHT).contains(&y)
            && (x - 48.).abs() < presence_width(working) * 0.5
    }

    fn presence_strip(
        status: crate::capture_menu::Presence,
        reduce_motion: bool,
    ) -> impl IntoElement {
        let working = status.working.iter().flatten().count();
        let pill = |width: f32, label: String| {
            h_flex()
                .id("open-working-crew")
                .aria_label(label)
                .w(px(width))
                .h(px(STRIP_HEIGHT))
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(gpui::rgba(0xffffff2e))
                .bg(gpui::rgba(0x20222980))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    let anchor = window.bounds();
                    let display = window.display(cx).map(|display| display.id());
                    cx.defer(move |cx| crate::capture_menu::show_crew(anchor, display, cx));
                })
        };
        let mut strip = v_flex()
            .absolute()
            .top(px(STRIP_TOP))
            .w_full()
            .gap(px(2.))
            .items_center();
        if working > 0 {
            let mut workers = pill(
                presence_width(working),
                format!("Show Crew · {working} working"),
            );
            for (slot, role) in status
                .working
                .into_iter()
                .enumerate()
                .filter_map(|(slot, role)| Some((slot, role?)))
            {
                let frame = move |face: gpui::Div, time: f32| {
                    // Each face hops twice a cycle, a beat after its neighbor,
                    // over a shadow that shrinks and fades as it rises.
                    let wave = (time * 2. - slot as f32 * 0.12).rem_euclid(1.);
                    let lift = (std::f32::consts::PI * (wave * 2.).min(1.)).sin().powi(2);
                    face.relative()
                        .child(crate::capture_menu::portrait(role, lift))
                        .child(
                            div()
                                .absolute()
                                .bottom(px(-3.))
                                .left(px(7.5 - 5. * (1. - 0.45 * lift)))
                                .w(px(10. * (1. - 0.45 * lift)))
                                .h(px(2.))
                                .rounded_full()
                                .bg(gpui::white().opacity(0.32 * (1. - 0.6 * lift))),
                        )
                };
                workers = if reduce_motion {
                    workers.child(frame(div(), 0.6))
                } else {
                    workers.child(
                        div().with_animation(
                            ("crew-bob", slot),
                            Animation::new(Duration::from_millis(3400))
                                .repeat()
                                .with_max_fps(20.),
                            frame,
                        ),
                    )
                };
            }
            strip = strip.child(workers);
        }
        strip
    }

    /// How long a jiggle plays, in seconds.
    const JIGGLE_SECONDS: f32 = 1.1;
    /// A flick: at least this far (points) between two 50 ms looks, so
    /// about 3,600 points a second.
    const FLICK_DISTANCE: f32 = 180.;
    /// No new jiggle sooner than this after the last one.
    const FLICK_COOLDOWN: Duration = Duration::from_millis(1800);

    /// Which way the pointer flicked, each axis from -1 to 1, when it moved
    /// at least [`FLICK_DISTANCE`] between two looks.
    pub(super) fn flick(from: (f32, f32), to: (f32, f32)) -> Option<(f32, f32)> {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let distance = (dx * dx + dy * dy).sqrt();
        (distance >= FLICK_DISTANCE).then(|| (dx / distance, dy / distance))
    }

    fn follow_cursor(
        window: gpui::AnyWindowHandle,
        cx: &mut Context<AvatarView>,
    ) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            let mut last_offset: Option<(f32, f32)> = None;
            let mut last_jiggle: Option<Instant> = None;
            let mut last_moved = Instant::now();
            loop {
                // Track closely while the pointer moves; once it has been
                // still for a moment, check far less often.
                let pace = if last_moved.elapsed() < CURSOR_SETTLE {
                    CURSOR_ACTIVE_POLL
                } else {
                    CURSOR_IDLE_POLL
                };
                cx.background_executor()
                    .timer(crate::power::interval(pace))
                    .await;
                let offset = cx.update(|cx| crate::capture_menu::cursor_offset(window, cx));
                if offset != last_offset {
                    last_moved = Instant::now();
                }
                // A sudden burst of pointer movement shakes him up.
                let flicked = last_offset
                    .zip(offset)
                    .and_then(|(from, to)| flick(from, to))
                    .filter(|_| last_jiggle.is_none_or(|at| at.elapsed() >= FLICK_COOLDOWN));
                last_offset = offset;
                if let Some((x, y)) = flicked {
                    let jiggled = this.update(cx, |avatar, cx| {
                        // Not while he is being dragged or mid-reaction to
                        // something that matters more, like the menu.
                        let busy = avatar.pressed_at.is_some()
                            || avatar.reaction.is_some_and(|(reaction, at)| {
                                !matches!(reaction, super::Reaction::Jiggle(..))
                                    && at.elapsed().as_secs_f32() < 1.2
                            });
                        if busy || cx.reduce_motion() {
                            return false;
                        }
                        avatar.reaction = Some((
                            super::Reaction::Jiggle(x.clamp(-1., 1.), y.clamp(-1., 1.)),
                            Instant::now(),
                        ));
                        cx.notify();
                        true
                    });
                    if matches!(jiggled, Ok(true)) {
                        last_jiggle = Some(Instant::now());
                    }
                }
                let target = offset.and_then(|(dx, dy)| cursor_look(dx, dy));
                let pointer = cx.update(|cx| crate::capture_menu::cursor_in_window(window, cx));
                let through = this.update(cx, |avatar, cx| {
                    let through = !avatar.palette_open
                        && avatar.pressed_at.is_none()
                        && !pointer.is_some_and(|(x, y)| {
                            let status = crate::capture_menu::presence(cx);
                            over_avatar(x, y, crate::capture_menu::decisions(cx) > 0)
                                || over_presence(x, y, status.working.iter().flatten().count())
                        });
                    let changed = avatar.click_through != Some(through);
                    avatar.click_through = Some(through);
                    changed.then_some(through)
                });
                if let Ok(Some(through)) = through {
                    cx.update(|cx| crate::capture_menu::set_click_through(window, through, cx));
                }
                let updated = this.update(cx, |avatar, cx| {
                    let moved = match (avatar.cursor, target) {
                        (Some(a), Some(b)) => (a.0 - b.0).abs() + (a.1 - b.1).abs() > 0.04,
                        (None, None) => false,
                        _ => true,
                    };
                    if moved {
                        avatar.cursor = target;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
    }

    /// How strongly `reaction` shows `elapsed` seconds after it began, and
    /// whether it is over.
    fn reaction_weight(reaction: super::Reaction, elapsed: f32) -> f32 {
        use super::Reaction::*;
        match reaction {
            LookAt(..) => hold(elapsed, 0., 2.4, 0.25),
            Greet => hold(elapsed, 0., 1.8, 0.25),
            Cheer => hold(elapsed, 0., 1.3, 0.2),
            Wink => hold(elapsed, 0., 0.8, 0.12),
            PopIn | PopOut => arm_reach(elapsed),
            Toss(..) => hold(elapsed, 0., 1.6, 0.2),
            Gulp => hold(elapsed, 0., 0.95, 0.1),
            Jiggle(..) => hold(elapsed, 0., JIGGLE_SECONDS, 0.08),
        }
    }

    /// A single smooth rise and fall across `from..to`, else 0.
    fn pulse(time: f32, from: f32, to: f32) -> f32 {
        if time <= from || time >= to {
            0.
        } else {
            ((time - from) / (to - from) * std::f32::consts::PI).sin()
        }
    }

    /// What a reaction does to the body, on top of the idle pose.
    pub(super) fn react_body(reaction: super::Reaction, elapsed: f32, pose: &mut Pose) {
        use std::f32::consts::TAU;
        let t = elapsed;
        match reaction {
            super::Reaction::Toss(..) => {
                // Crouch, spring up as the menu leaves, land soft.
                pose.squash += pulse(t, 0., 0.12) * 0.55 - pulse(t, 0.1, 0.42) * 0.3
                    + pulse(t, 0.4, 0.56) * 0.35;
                pose.hop += pulse(t, 0.1, 0.42) * 7.;
                pose.squint = pose.squint.max(pulse(t, 0.08, 1.2) * 0.8);
            }
            super::Reaction::Gulp => {
                // Cheeks full and tall, a big swallow, then a jiggle.
                let jiggle = if (0.4..0.9).contains(&t) {
                    ((t - 0.4) * 3. * TAU).sin() * (0.9 - t) * 0.7
                } else {
                    0.
                };
                pose.squash += -pulse(t, 0., 0.16) * 0.45 + pulse(t, 0.14, 0.4) * 0.75 + jiggle;
                pose.shut = pose.shut.max(pulse(t, 0.14, 0.42));
                pose.brows = pose.brows.max(pulse(t, 0., 0.2));
                pose.squint = pose.squint.max(pulse(t, 0.4, 0.95) * 0.8);
            }
            super::Reaction::Jiggle(..) => {
                // A springy wobble that settles, with two little bounces.
                if t < JIGGLE_SECONDS {
                    let fade = 1. - t / JIGGLE_SECONDS;
                    pose.squash += (t * 4.5 * TAU).sin() * fade * fade * 0.7;
                }
                pose.hop += pulse(t, 0., 0.32) * 10. + pulse(t, 0.32, 0.6) * 5.;
                pose.brows = pose.brows.max(pulse(t, 0., 0.7));
            }
            _ => {}
        }
        pose.squash = pose.squash.clamp(-1., 1.);
    }

    /// How far the arm has reached out `elapsed` seconds into a pop: it eases
    /// out to reach the note, holds while the puff plays, then draws back.
    pub(super) fn arm_reach(elapsed: f32) -> f32 {
        let reach = super::ARM_REACH.as_secs_f32();
        let puffed = reach + super::ARM_PUFF.as_secs_f32();
        let done = puffed + super::ARM_RETRACT.as_secs_f32();
        if elapsed <= 0. || elapsed >= done {
            0.
        } else if elapsed < reach {
            1. - (1. - elapsed / reach).powi(3)
        } else if elapsed < puffed {
            1.
        } else {
            1. - (elapsed - puffed) / super::ARM_RETRACT.as_secs_f32()
        }
    }

    /// How many bounces the avatar makes while a sticky pops in or out.
    const DANCE_BEATS: f32 = 2.25;
    /// How high each dance bounce goes, in points.
    const DANCE_HOP: f32 = 13.;

    pub(super) fn dance_bounce(elapsed: f32) -> f32 {
        (elapsed * DANCE_BEATS * std::f32::consts::TAU).sin().abs() * DANCE_HOP
    }

    pub(super) fn dance_squash(elapsed: f32) -> f32 {
        (elapsed * DANCE_BEATS * std::f32::consts::TAU).cos() * 0.3
    }

    /// Three sparkles circling the head, as `(x, y, opacity)` in points from
    /// the character's top-left. `dance` fades them in and out with the pop.
    pub(super) fn sparkles(elapsed: f32, dance: f32) -> [(f32, f32, f32); 3] {
        std::array::from_fn(|index| {
            let phase =
                elapsed * std::f32::consts::TAU * 0.9 + index as f32 * std::f32::consts::TAU / 3.;
            let flicker =
                0.5 + 0.5 * (elapsed * std::f32::consts::TAU * 3. + index as f32 * 2.).sin();
            (
                42. + 32. * phase.cos(),
                32.5 + 24. * phase.sin(),
                dance * flicker,
            )
        })
    }

    /// Where the puff is through its life, 0 to 1, or none outside it.
    pub(super) fn puff_progress(elapsed: f32) -> Option<f32> {
        let reach = super::ARM_REACH.as_secs_f32();
        let puffed = reach + super::ARM_PUFF.as_secs_f32();
        (reach..puffed)
            .contains(&elapsed)
            .then(|| (elapsed - reach) / super::ARM_PUFF.as_secs_f32())
    }

    /// A small unplanned beat the avatar may play once per idle loop, so it
    /// does not repeat the same script every time round.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(super) enum IdleBeat {
        /// A little bounce on the spot.
        Hop,
        /// A quick wobble, squashing side to side.
        Wiggle,
        /// A glance off to one side with a raised brow.
        Glance,
    }

    /// Picks this loop's beat, or none. Two loops in three get one, and the
    /// beat itself rotates, so the avatar fidgets "here and there".
    pub(super) fn idle_beat(cycle: u64) -> Option<IdleBeat> {
        let mixed = cycle
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(29)
            .wrapping_mul(0xBF58_476D_1CE4_E5B9);
        match (mixed >> 32) % 6 {
            0 => Some(IdleBeat::Hop),
            1 => Some(IdleBeat::Wiggle),
            2 => Some(IdleBeat::Glance),
            _ => None,
        }
    }

    /// How strongly `beat` is playing at `time` (0 to 1) within the loop.
    /// Each beat sits in a quiet stretch, clear of blinks and the other looks.
    pub(super) fn beat_strength(beat: IdleBeat, time: f32) -> f32 {
        match beat {
            IdleBeat::Hop => hold(time, 22.0, 23.2, 0.2),
            IdleBeat::Wiggle => hold(time, 16.2, 17.4, 0.2),
            IdleBeat::Glance => hold(time, 29.6, 31.0, 0.25),
        }
    }

    fn lerp(from: f32, to: f32, amount: f32) -> f32 {
        from + (to - from) * amount
    }

    /// Late at night the avatar is a little sleepy.
    fn sleepy() -> bool {
        use chrono::Timelike as _;
        let hour = chrono::Local::now().hour();
        hour >= 22 || hour < 6
    }

    fn avatar_window(cx: &mut App) -> Option<gpui::AnyWindowHandle> {
        cx.windows()
            .into_iter()
            .find(|window| window.downcast::<AvatarView>().is_some())
    }

    fn hide_avatar(cx: &mut App) {
        for window in cx.windows() {
            if let Some(avatar) = window.downcast::<AvatarView>() {
                avatar
                    .update(cx, |_, window, _| window.remove_window())
                    .log_err();
            }
        }
        cx.defer(crate::sticky::sync);
    }

    /// Smoothly 0 → 1 → 0 across `start..end`, holding 1 between the ramps.
    fn hold(time: f32, start: f32, end: f32, ramp: f32) -> f32 {
        if time <= start || time >= end {
            return 0.;
        }
        let edge = ((time - start).min(end - time) / ramp).clamp(0., 1.);
        edge * edge * (3. - 2. * edge)
    }

    /// How open the eyes are at `time` seconds into the loop: 1 is open.
    /// Includes a double blink and a happy squint at the top of the loop.
    fn eye_openness(time: f32) -> f32 {
        const BLINKS: [f32; 9] = [2.2, 6.5, 10.8, 11.15, 15.6, 19.4, 23.8, 27.6, 30.6];
        const BLINK_SECONDS: f32 = 0.18;
        let blink = BLINKS
            .iter()
            .map(|blink| ((time - blink).abs() / (BLINK_SECONDS / 2.)).min(1.))
            .fold(1., f32::min);
        blink
    }

    fn squint(time: f32) -> f32 {
        hold(time, 0.3, 1.6, 0.25)
    }

    /// The wink closes only the left eye.
    fn wink(time: f32) -> f32 {
        hold(time, 21.0, 21.55, 0.12)
    }

    /// Where the eyes look at `time`, each axis from -1 to 1: negative x is
    /// left, negative y is up. Left, up-right, a sweep from left to right,
    /// right, a curious look up-left, and a peek down-left.
    pub(super) fn look(time: f32) -> (f32, f32) {
        let up_right = hold(time, 8.0, 9.2, 0.3);
        let curious = hold(time, 24.5, 26.2, 0.35);
        let peek = hold(time, 28.0, 28.9, 0.3);
        let x = -hold(time, 4.0, 5.6, 0.3) + up_right * 0.7 - hold(time, 13.0, 13.9, 0.25)
            + hold(time, 13.7, 14.9, 0.25)
            + hold(time, 17.0, 18.6, 0.3)
            - curious * 0.6
            - peek * 0.5;
        let y = -up_right * 0.7 - curious * 0.5 + peek * 0.6;
        (x.clamp(-1., 1.), y)
    }

    /// How far each eyebrow is raised at `time`, left then right; negative
    /// lowers it. Both rise in surprise, with each glance and with the
    /// squint; the right one alone looks skeptical, the left one curious, and
    /// the winking eye's brow dips while the other lifts.
    fn brow_lift(time: f32) -> (f32, f32) {
        let (x, y) = look(time);
        let both = (hold(time, 10.0, 10.8, 0.2) * 0.9)
            .max(x.abs() * 0.45)
            .max(squint(time) * 0.7)
            - y.max(0.) * 0.4;
        let wink = wink(time);
        let left = (both + hold(time, 24.5, 26.2, 0.35) * 0.6) * (1. - wink) - wink * 0.6;
        let right = (both + hold(time, 19.8, 20.9, 0.25)).max(wink);
        (left, right)
    }

    /// The body's pose during a trick. A plain idle pose has `turn` 1,
    /// `side` 0 and nothing else set.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(super) struct Pose {
        /// Cosine of the turn: 1 faces you, -1 shows the back.
        pub turn: f32,
        /// Sine of the turn, which way the front is swinging.
        pub side: f32,
        /// A spin about the upright axis, else a forward flip.
        pub spin: bool,
        /// Height of the jump in points.
        pub hop: f32,
        /// Positive squashes the body wide and short, negative stretches it.
        pub squash: f32,
        /// How far the arm is out, 0 to 1, and its wave, -1 to 1.
        pub arm: f32,
        pub wave: f32,
        /// A happy squint, 0 to 1.
        pub squint: f32,
        /// Eyes shut, 0 to 1, as in a yawn.
        pub shut: f32,
        /// Both brows raised, 0 to 1.
        pub brows: f32,
        /// How strongly the eyes look straight at you, 0 to 1.
        pub at_you: f32,
    }

    const REST: Pose = Pose {
        turn: 1.,
        side: 0.,
        spin: true,
        hop: 0.,
        squash: 0.,
        arm: 0.,
        wave: 0.,
        squint: 0.,
        shut: 0.,
        brows: 0.,
        at_you: 0.,
    };
    /// How tall the jump is, in points; the window leaves this much room.
    const AVATAR_HOP: f32 = 12.;
    #[cfg(test)]
    pub(super) const AVATAR_HOP_FOR_TESTS: f32 = AVATAR_HOP;
    /// How deep the cloud is front to back, as a share of its width, so it
    /// never turns paper-thin edge-on.
    const AVATAR_DEPTH: f32 = 0.42;
    /// How far the face slides around the head as it turns, in points.
    const FACE_TRAVEL: f32 = 15.;
    /// How far the darker side shows past the front as it turns, in points.
    const SIDE_DEPTH: f32 = 6.;

    /// The tricks the avatar takes turns at, one every [`AVATAR_TRICK_EVERY`].
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(super) enum Trick {
        /// Jumps and turns all the way round about its upright axis.
        Spin,
        /// Jumps and turns a forward somersault.
        Flip,
        /// Reaches an arm out and waves hello, smiling at you.
        Wave,
        /// Wobbles like jelly, settling down.
        Jelly,
        /// Three quick hops, the last one biggest.
        Bounces,
        /// A slow, eyes-shut stretch up tall, then a shake.
        Stretch,
        /// Ducks down low, then pops up wide-eyed.
        Peekaboo,
        /// A little dance: swings side to side on the beat, grinning.
        Shimmy,
        /// Ah… ah… a big squashed sneeze, then a dazed jiggle.
        Sneeze,
        /// Nods off, sinking and breathing slow, then jolts awake.
        Doze,
    }

    pub(super) const TRICKS: [Trick; 10] = [
        Trick::Spin,
        Trick::Wave,
        Trick::Flip,
        Trick::Jelly,
        Trick::Bounces,
        Trick::Stretch,
        Trick::Peekaboo,
        Trick::Shimmy,
        Trick::Sneeze,
        Trick::Doze,
    ];

    fn trick_length(trick: Trick) -> f32 {
        match trick {
            Trick::Spin | Trick::Flip => AVATAR_TRICK.as_secs_f32(),
            Trick::Wave => 2.2,
            Trick::Jelly => 1.4,
            Trick::Bounces => 1.5,
            Trick::Stretch => 2.6,
            Trick::Peekaboo => 1.6,
            Trick::Shimmy => 2.4,
            Trick::Sneeze => 1.9,
            Trick::Doze => 3.4,
        }
    }

    /// Which trick plays at `elapsed` seconds, and how far through it it is
    /// (0 to 1). Each one ends as its turn is up, so the first plays just
    /// before the first [`AVATAR_TRICK_EVERY`] has passed.
    pub(super) fn trick_at(elapsed: f32) -> Option<(Trick, f32)> {
        let period = AVATAR_TRICK_EVERY.as_secs_f32();
        let turn = (elapsed / period) as usize;
        let trick = TRICKS[turn % TRICKS.len()];
        let length = trick_length(trick);
        let progress = (elapsed - turn as f32 * period - (period - length)) / length;
        (0.0..1.0).contains(&progress).then_some((trick, progress))
    }

    /// The pose for the trick playing at `elapsed`, or rest between tricks.
    #[cfg(test)]
    pub(super) fn trick(elapsed: f32) -> Pose {
        trick_for(elapsed, false)
    }

    /// Metal barely gives: the wrench keeps this share of any squash or stretch.
    const WRENCH_GIVE: f32 = 0.3;

    /// The wrench plays tool tricks in place of the softer ones: it twirls
    /// twice like a mechanic flipping it in hand, and ratchets instead of
    /// wobbling like jelly.
    pub(super) fn trick_for(elapsed: f32, wrench: bool) -> Pose {
        use std::f32::consts::{PI, TAU};
        let Some((trick, progress)) = trick_at(elapsed) else {
            return REST;
        };
        if wrench {
            match trick {
                Trick::Spin => {
                    const CROUCH: f32 = 0.16;
                    const LAND: f32 = 0.86;
                    let air = ((progress - CROUCH) / (LAND - CROUCH)).clamp(0., 1.);
                    // Two turns, quick in the middle, settling flat-footed.
                    let angle = (0.5 - (air * PI).cos() / 2.) * 2. * TAU;
                    let clank = if progress > LAND {
                        (((progress - LAND) / (1. - LAND)) * PI).sin()
                    } else {
                        0.
                    };
                    return Pose {
                        turn: angle.cos(),
                        side: angle.sin(),
                        spin: true,
                        hop: (air * PI).sin() * AVATAR_HOP,
                        squash: clank * 0.6,
                        brows: clank,
                        ..REST
                    };
                }
                Trick::Jelly => {
                    // Three cranks: wind round under load, then snap back
                    // with a click, like tightening a bolt.
                    let crank = (progress * 3.).fract();
                    let wind = (crank / 0.7).min(1.);
                    let angle = if crank < 0.7 {
                        -0.95 * wind * wind
                    } else {
                        -0.95 * (1. - ((crank - 0.7) / 0.08).min(1.))
                    };
                    let click = if (0.76..0.95).contains(&crank) {
                        ((crank - 0.76) / 0.19 * PI).sin()
                    } else {
                        0.
                    };
                    return Pose {
                        turn: angle.cos(),
                        side: angle.sin(),
                        spin: true,
                        hop: click * 2.5,
                        squint: wind.min(1.) * 0.7 * (1. - click),
                        brows: click,
                        ..REST
                    };
                }
                _ => {}
            }
        }
        let bump = |from: f32, to: f32| -> f32 {
            if progress <= from || progress >= to {
                0.
            } else {
                ((progress - from) / (to - from) * PI).sin()
            }
        };
        match trick {
            Trick::Spin | Trick::Flip => {
                const CROUCH: f32 = 0.16;
                const LAND: f32 = 0.86;
                let air = ((progress - CROUCH) / (LAND - CROUCH)).clamp(0., 1.);
                let eased = 0.5 - (air * PI).cos() / 2.;
                let angle = eased * TAU;
                let squash = if progress < CROUCH {
                    (progress / CROUCH * PI).sin()
                } else if progress > LAND {
                    (((progress - LAND) / (1. - LAND)) * PI).sin() * 0.8
                } else {
                    -(air * PI).sin() * 0.35
                };
                Pose {
                    turn: angle.cos(),
                    side: angle.sin(),
                    spin: trick == Trick::Spin,
                    hop: (air * PI).sin() * AVATAR_HOP,
                    squash,
                    ..REST
                }
            }
            Trick::Wave => {
                let out = hold(progress, 0., 1., 0.18);
                Pose {
                    arm: out,
                    wave: (progress * 5. * TAU).sin() * out,
                    squint: out * 0.8,
                    brows: out * 0.6,
                    at_you: out,
                    hop: bump(0., 0.16) * 3.,
                    ..REST
                }
            }
            Trick::Jelly => Pose {
                squash: (progress * 4.5 * TAU).sin() * (1. - progress).powi(2) * 0.9,
                squint: bump(0., 1.) * 0.5,
                ..REST
            },
            Trick::Bounces => {
                let hops = [(0., 0.3, 5.), (0.3, 0.6, 7.), (0.6, 1., AVATAR_HOP)];
                let mut pose = REST;
                for (from, to, height) in hops {
                    let span = to - from;
                    // A quick crouch, the hop, and a squash as it lands.
                    pose.hop += bump(from + span * 0.15, to - span * 0.1) * height;
                    pose.squash += bump(from, from + span * 0.15) * 0.5
                        + bump(to - span * 0.1, to) * 0.4
                        - bump(from + span * 0.15, to - span * 0.1) * 0.2;
                }
                pose.brows = bump(0.55, 1.) * 0.7;
                pose
            }
            Trick::Stretch => {
                let reach = hold(progress, 0.05, 0.72, 0.28);
                let shake = bump(0.72, 1.) * (progress * 7. * TAU).sin() * 0.35;
                Pose {
                    squash: -reach * 0.55 + shake,
                    shut: hold(progress, 0.08, 0.74, 0.12),
                    brows: reach * 0.9,
                    ..REST
                }
            }
            Trick::Peekaboo => {
                let duck = hold(progress, 0., 0.55, 0.18);
                let pop = bump(0.5, 0.85);
                Pose {
                    squash: duck * 0.95 - pop * 0.4 + bump(0.85, 1.) * 0.3,
                    shut: duck,
                    hop: pop * AVATAR_HOP * 0.8,
                    brows: pop.max(bump(0.5, 1.)),
                    at_you: bump(0.5, 1.),
                    ..REST
                }
            }
            Trick::Shimmy => {
                let groove = hold(progress, 0., 1., 0.12);
                // Half-turns left and right, a bounce on every beat.
                let angle = (progress * 4. * TAU).sin() * 0.42 * groove;
                Pose {
                    turn: angle.cos(),
                    side: angle.sin(),
                    hop: (progress * 8. * PI).sin().abs() * 3. * groove,
                    squash: (progress * 8. * TAU).cos() * 0.15 * groove,
                    squint: groove * 0.9,
                    brows: groove * 0.4,
                    at_you: groove,
                    ..REST
                }
            }
            Trick::Sneeze => {
                // Two breaths in, each taller, eyes screwing up…
                let ah = hold(progress, 0.04, 0.5, 0.14);
                let build = ((progress - 0.04) / 0.46).clamp(0., 1.);
                let choo = bump(0.48, 0.64);
                let daze = if progress > 0.64 {
                    ((progress - 0.64) * 6. * TAU).sin() * (1. - progress) * 1.4
                } else {
                    0.
                };
                Pose {
                    squash: (-ah * (0.2 + 0.45 * build) + choo * 0.95 + daze).clamp(-1., 1.),
                    shut: (ah * (0.3 + 0.4 * build)).max(hold(progress, 0.47, 0.68, 0.04)),
                    brows: ah * 0.9,
                    hop: choo * 4.,
                    at_you: bump(0.66, 1.),
                    ..REST
                }
            }
            Trick::Doze => {
                let asleep = hold(progress, 0.04, 0.74, 0.3);
                let breath = (progress * 3. * TAU).sin() * 0.07;
                let jolt = bump(0.73, 0.86);
                Pose {
                    squash: (asleep * (0.32 + breath) - jolt * 0.45 + bump(0.86, 1.) * 0.25)
                        .clamp(-1., 1.),
                    shut: asleep,
                    hop: jolt * 8.,
                    brows: jolt.max(bump(0.73, 1.)),
                    at_you: bump(0.73, 1.),
                    ..REST
                }
            }
        }
    }

    /// The floating character that opens the menu from any app.
    pub struct AvatarView {
        /// Bumped for each meeting alert; a new value starts a new shake.
        alerts: usize,
        /// The tricks run on their own clock, independent of the idle loop.
        born: Instant,
        pressed_at: Option<Point<Pixels>>,
        dragged: bool,
        palette_open: bool,
        /// Whether the window currently lets clicks through, once known.
        click_through: Option<bool>,
        _transparency: gpui::Subscription,
        _moved: gpui::Subscription,
        reaction: Option<(super::Reaction, Instant)>,
        /// Where the eyes follow the pointer when it is close, like `look`.
        cursor: Option<(f32, f32)>,
        _cursor: gpui::Task<()>,
    }

    impl AvatarView {
        fn press(&mut self, event: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
            self.pressed_at = Some(event.position);
            self.dragged = false;
        }

        fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, _: &mut Context<Self>) {
            let Some(pressed_at) = self.pressed_at else {
                return;
            };
            if self.dragged || event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let moved = event.position - pressed_at;
            if moved.x.abs() > AVATAR_DRAG_DISTANCE || moved.y.abs() > AVATAR_DRAG_DISTANCE {
                self.dragged = true;
                window.start_window_move();
            }
        }

        fn release(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
            if self.pressed_at.take().is_some() && !self.dragged {
                let anchor = window.bounds();
                let display = window.display(cx).map(|display| display.id());
                cx.defer(move |cx| crate::capture_menu::toggle(anchor, display, cx));
            }
        }

        fn close_palette(&mut self, _: &mut Window, cx: &mut Context<Self>) {
            if self.palette_open {
                self.palette_open = false;
                cx.notify();
            }
        }

        fn pick_shape(&mut self, index: usize, cx: &mut Context<Self>) {
            let Some(shape) = AVATAR_SHAPES.get(index) else {
                return;
            };
            let previous = avatar_swatch();
            AVATAR_SHAPE.store(index, Ordering::Relaxed);
            if previous != avatar_swatch() {
                cx.defer(crate::sticky::refresh);
            }
            std::fs::write(avatar_shape_file(), shape.name).log_err();
            cx.notify();
        }

        fn pick_color(&mut self, index: usize, cx: &mut Context<Self>) {
            let palette = avatar_shape().palette;
            let Some((name, _)) = palette.swatches().nth(index) else {
                return;
            };
            palette.selected.store(index, Ordering::Relaxed);
            std::fs::write(paths::data_dir().join(palette.file), name).log_err();
            cx.defer(crate::sticky::refresh);
            cx.notify();
        }
    }

    impl Render for AvatarView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let shape = avatar_shape();
            let palette = shape.palette;
            let selected = palette.selected.load(Ordering::Relaxed);
            // Keep both six and seven swatches per row inside the 86 pt picker.
            let swatch_size = if palette.extra.is_some() { 10. } else { 11. };
            let color: Hsla = rgb(avatar_swatch()).into();
            let dark = color.l < 0.3;
            let mut shade = color;
            // A dark body gets a lighter rim, or its edge would vanish.
            shade.l = if dark { color.l + 0.12 } else { color.l * 0.82 };
            let ink: Hsla = rgb(if dark { AVATAR_LIGHT_INK } else { AVATAR_INK }).into();
            // The artwork is drawn on a 120 × 100 grid and shown at 0.65.
            let width = px(78.);
            let height = px(65.);
            let born = self.born;
            let body_path = shape.path;
            let shine = shape.shine;
            // The open jaw cuts into the forehead. Keep the brows below the notch
            // and the glint on the left jaw as the head turns.
            let open_jaw = shape.name == "Wrench";
            let wrench = open_jaw;
            let pacman = shape.name == "Pac-Man";
            let face_travel = if open_jaw || pacman {
                FACE_TRAVEL * 0.5
            } else {
                FACE_TRAVEL
            };
            let selected_shape = AVATAR_SHAPE.load(Ordering::Relaxed);
            let reaction = self.reaction;
            let cursor = self.cursor;
            let sleepy = sleepy();
            let status = crate::capture_menu::presence(cx);
            let decisions = crate::capture_menu::decisions(cx);
            let character = div()
                .id("brainz-avatar")
                .relative()
                .w(px(84.))
                .h(px(74. + AVATAR_HOP))
                .with_animation(
                    "brainz-avatar-idle",
                    // Idle motion is slow; redrawing at the display's full
                    // refresh rate kept the Mac awake ~100 times a second.
                    Animation::new(AVATAR_LOOP)
                        .repeat()
                        .with_max_fps(crate::power::idle_fps()),
                    move |this, delta| {
                        let time = delta * AVATAR_LOOP.as_secs_f32();
                        let mut pose = trick_for(born.elapsed().as_secs_f32(), wrench);
                        let cycle =
                            (born.elapsed().as_secs_f32() / AVATAR_LOOP.as_secs_f32()) as u64;
                        let beat = idle_beat(cycle);
                        let beat_amount = beat.map_or(0., |beat| beat_strength(beat, time));
                        if let Some(IdleBeat::Hop) = beat {
                            pose.hop += beat_amount * AVATAR_HOP * 0.7;
                        }
                        if let Some(IdleBeat::Wiggle) = beat {
                            pose.squash += (time * 9.).sin() * beat_amount * 0.45;
                        }
                        // The avatar dances while a sticky pops in or out.
                        let mut sparkle_points = [(0., 0., 0.); 3];
                        if let Some((reaction, began)) = reaction
                            && matches!(reaction, super::Reaction::PopIn | super::Reaction::PopOut)
                        {
                            let elapsed = began.elapsed().as_secs_f32();
                            let dance = arm_reach(elapsed);
                            pose.hop += dance_bounce(elapsed) * dance;
                            pose.squash += dance_squash(elapsed) * dance;
                            sparkle_points = sparkles(elapsed, dance);
                        }
                        if let Some((reaction, began)) = reaction {
                            react_body(reaction, began.elapsed().as_secs_f32(), &mut pose);
                        }
                        if wrench {
                            pose.squash *= WRENCH_GIVE;
                        }
                        // A turning solid keeps its depth edge-on; the face
                        // rides round the curve, squeezing towards the edge
                        // and fading out before the back comes round.
                        let silhouette = pose.turn.abs() + pose.side.abs() * AVATAR_DEPTH;
                        let (stretch_x, stretch_y) =
                            (1. + 0.14 * pose.squash, 1. - 0.14 * pose.squash);
                        let (scale_x, scale_y) = if pose.spin {
                            (silhouette * stretch_x, stretch_y)
                        } else {
                            (stretch_x, silhouette * stretch_y)
                        };
                        let body_scale = Transformation::scale(size(scale_x, scale_y));
                        let (turn_x, turn_y) = if pose.spin {
                            (pose.turn.max(0.) * stretch_x, stretch_y)
                        } else {
                            (stretch_x, pose.turn.max(0.) * stretch_y)
                        };
                        let (slide_x, slide_y) = if pose.spin {
                            (pose.side * face_travel, 0.)
                        } else {
                            (0., -pose.side * face_travel * 0.8)
                        };
                        // Keep both eyes and brows on the solid side of the bite.
                        let slide_x = slide_x - if pacman { 6. * turn_x } else { 0. };
                        let (side_x, side_y) = if pose.spin {
                            (-pose.side * SIDE_DEPTH, 0.)
                        } else {
                            (0., pose.side * SIDE_DEPTH)
                        };
                        let facing = pose.turn > 0.08;
                        let face_alpha = ((pose.turn - 0.08) / 0.3).clamp(0., 1.);
                        let ink = ink.opacity(face_alpha);
                        // The back is a touch darker than the front.
                        let front = if pose.turn < 0. { shade } else { color };
                        // No ground shadow: he floats, drifting gently up and down.
                        let bob = (time / 4. * std::f32::consts::TAU).sin() * 1.8;
                        // Keep the feet planted while squashing, then lift.
                        let (mut look_x, mut look_y) = look(time);
                        if let Some((x, y)) = cursor {
                            look_x = lerp(look_x, x, 0.85);
                            look_y = lerp(look_y, y, 0.85);
                        }
                        let (mut left_brow, mut right_brow) = brow_lift(time);
                        if let Some(IdleBeat::Glance) = beat {
                            // Glance towards the side this cycle picks, and
                            // lift the brow that goes with it.
                            let side = if cycle.is_multiple_of(2) { -1. } else { 1. };
                            look_x = (look_x + side * beat_amount * 0.8).clamp(-1., 1.);
                            right_brow += beat_amount * 0.5;
                        }
                        let mut squinting = squint(time);
                        let mut winking = wink(time);
                        let mut cheer_hop = 0.;
                        let mut arm = 0.;
                        let mut puff = None;
                        let mut wave = 0.;
                        if let Some((reaction, began)) = reaction {
                            let elapsed = began.elapsed().as_secs_f32();
                            let weight = reaction_weight(reaction, elapsed);
                            let (target, brows, squint_to) = match reaction {
                                super::Reaction::LookAt(x, y) => (Some((x, y)), 0.35, 0.),
                                super::Reaction::Greet => (Some((0., 0.)), 1., 0.5),
                                super::Reaction::Cheer => (None, 0.8, 1.),
                                super::Reaction::Wink => (None, 0., 0.),
                                super::Reaction::PopIn | super::Reaction::PopOut => (None, 0.6, 0.),
                                super::Reaction::Toss(x, y) => (Some((x, y)), 0.5, 0.),
                                super::Reaction::Gulp => (None, 0., 0.),
                                super::Reaction::Jiggle(x, y) => (Some((x, y)), 0.9, 0.3),
                            };
                            if let Some((x, y)) = target {
                                look_x = lerp(look_x, x, weight);
                                look_y = lerp(look_y, y, weight);
                            }
                            left_brow = left_brow.max(brows * weight);
                            right_brow = right_brow.max(brows * weight);
                            squinting = squinting.max(squint_to * weight);
                            if reaction == super::Reaction::Wink {
                                winking = winking.max(weight);
                                right_brow = right_brow.max(weight * 0.8);
                                left_brow = left_brow.min(1. - weight * 1.6);
                            }
                            if reaction == super::Reaction::Cheer && elapsed < 1.3 {
                                cheer_hop = (elapsed / 1.3 * std::f32::consts::PI).sin() * 7.;
                            }
                            if matches!(reaction, super::Reaction::PopIn | super::Reaction::PopOut)
                            {
                                arm = arm_reach(elapsed);
                                puff = puff_progress(elapsed);
                                wave = (elapsed * DANCE_BEATS * std::f32::consts::TAU).sin();
                            }
                        }
                        // What the current trick asks of the face and arm.
                        squinting = squinting.max(pose.squint);
                        left_brow = left_brow.max(pose.brows);
                        right_brow = right_brow.max(pose.brows);
                        look_x = lerp(look_x, 0., pose.at_you);
                        look_y = lerp(look_y, 0., pose.at_you);
                        let mut raised = false;
                        if pose.arm > arm {
                            arm = pose.arm;
                            wave = pose.wave;
                            raised = true;
                        }
                        let look = look_x * LOOK_X;
                        let look_y = look_y * LOOK_Y;
                        let drowsy = if sleepy { 0.72 } else { 1. };
                        let open = eye_openness(time).min(1. - squinting * 0.45)
                            * drowsy
                            * (1. - pose.shut);
                        let planted = (1. - stretch_y) * 65. / 2. - pose.hop - cheer_hop;
                        let top = AVATAR_HOP + 4. + bob + planted;
                        let middle_x = 3. + 39.;
                        let middle_y = top + 32.5;
                        let eye = |center: f32, open: f32| {
                            let eye_height = (13. * open).max(1.5) * turn_y;
                            let eye_width = 6. * turn_x;
                            let x = middle_x
                                + slide_x
                                + (3. + center * 0.65 + look - middle_x) * turn_x;
                            let y = middle_y
                                + slide_y
                                + (top + 62. * 0.65 + look_y - middle_y) * turn_y;
                            div()
                                .absolute()
                                .left(px(x - eye_width / 2.))
                                .top(px(y - eye_height / 2.))
                                .w(px(eye_width))
                                .h(px(eye_height))
                                .rounded_full()
                                .bg(ink)
                        };
                        // The light comes from the top left: a glossy spot
                        // there, and rosy cheeks under the eyes.
                        let face = |grid_x: f32, grid_y: f32| {
                            (
                                middle_x + slide_x + (3. + grid_x * 0.65 - middle_x) * turn_x,
                                middle_y + slide_y + (top + grid_y * 0.65 - middle_y) * turn_y,
                            )
                        };
                        let (shine_x, shine_y) = if open_jaw {
                            (
                                middle_x + (shine.0 - 60.) * 0.65 * scale_x,
                                middle_y + (shine.1 - 50.) * 0.65 * scale_y,
                            )
                        } else {
                            face(shine.0, shine.1)
                        };
                        let shine_alpha = if dark { 0.16 } else { 0.5 } * face_alpha;
                        let cheek = |grid_x: f32| {
                            let (x, y) = face(grid_x, 76.);
                            let (w, h) = (9. * turn_x, 4.5 * turn_y);
                            div()
                                .absolute()
                                .left(px(x - w / 2.))
                                .top(px(y - h / 2.))
                                .w(px(w))
                                .h(px(h))
                                .rounded_full()
                                .bg(gpui::Hsla::from(rgb(0xff6b81)).opacity(0.32 * face_alpha))
                        };
                        // The arm is one soft noodle with a round mitt,
                        // hinged at a shoulder tucked behind the body's
                        // right side. It swings up from resting down along
                        // the body rather than sliding out sideways: level
                        // to reach for a sticky, raised high to wave.
                        let shoulder_x = middle_x + 30. * scale_x.abs();
                        let shoulder_y = middle_y - 6. * scale_y;
                        let reach_to = if raised { -0.6 } else { -0.1 };
                        let swing = if raised { 0.42 } else { 0.18 };
                        let arm_angle = lerp(1.3, reach_to, arm) + wave * swing * arm;
                        let mitt = (
                            shoulder_x + 11. * arm_angle.cos(),
                            shoulder_y + 11. * arm_angle.sin(),
                        );
                        let show_arm = arm > 0.01 && pose.turn > 0.5;
                        this.child(
                            svg()
                                .path(body_path)
                                .absolute()
                                .left(px(3. + side_x))
                                .top(px(top + 3. + side_y))
                                .w(width)
                                .h(height)
                                .text_color(shade)
                                .with_transformation(body_scale),
                        )
                        .when(show_arm, |this| {
                            this.child(
                                svg()
                                    .path("icons/brainz/avatar-arm.svg")
                                    .absolute()
                                    .left(px(shoulder_x - 20.))
                                    .top(px(shoulder_y - 20.))
                                    .size(px(40.))
                                    .text_color(front)
                                    .with_transformation(Transformation::rotate(gpui::radians(
                                        arm_angle,
                                    ))),
                            )
                        })
                        .child(
                            svg()
                                .path(body_path)
                                .absolute()
                                .left(px(3.))
                                .top(px(top))
                                .w(width)
                                .h(height)
                                .text_color(front)
                                .with_transformation(body_scale),
                        )
                        .when(facing, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .left(px(shine_x - 8. * turn_x))
                                    .top(px(shine_y - 4.5 * turn_y))
                                    .w(px(16. * turn_x))
                                    .h(px(9. * turn_y))
                                    .rounded_full()
                                    .bg(gpui::white().opacity(shine_alpha)),
                            )
                            .child(cheek(34.))
                            .child(cheek(86.))
                        })
                        .when(facing, |this| {
                            let brow = |path: &'static str, lift: f32| {
                                svg()
                                    .path(path)
                                    .absolute()
                                    .left(px(3. + slide_x + look * 0.6 * turn_x))
                                    .top(px(top
                                        + slide_y
                                        + (look_y * 0.5 - lift * BROW_LIFT) * turn_y))
                                    .w(width)
                                    .h(height)
                                    .text_color(ink)
                                    .with_transformation(Transformation::scale(size(
                                        turn_x.max(0.02),
                                        turn_y.max(0.02),
                                    )))
                            };
                            this.child(brow("icons/brainz/avatar-brow-left.svg", left_brow))
                                .child(brow("icons/brainz/avatar-brow-right.svg", right_brow))
                                .child(eye(45., open.min(1. - winking)))
                                .child(eye(75., open))
                        })
                        .when_some(puff, |this, progress| {
                            // The character sits 6 px into a 96 px window, so
                            // the puff must stay inside 8 px of the body's edge.
                            let size = 5. + 3. * progress;
                            let (center_x, center_y) = (mitt.0.min(88.), mitt.1);
                            this.child(
                                div()
                                    .absolute()
                                    .left(px(center_x - size / 2.))
                                    .top(px(center_y - size / 2.))
                                    .size(px(size))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(ink.opacity(1. - progress)),
                            )
                        })
                        .children(sparkle_points.into_iter().map(|(x, y, opacity)| {
                            div()
                                .absolute()
                                .left(px(x - 1.5))
                                .top(px(top + y - 1.5))
                                .size(px(3.))
                                .rounded_full()
                                .bg(ink.opacity(opacity))
                        }))
                    },
                );
            let alerts = self.alerts;
            // Always wrapped, so an alert never restarts the idle routine.
            // A dot when the menu holds something new for you.
            let character = div().relative().child(character).with_animation(
                ("brainz-avatar-alert", alerts),
                Animation::new(AVATAR_SHAKE),
                move |this, delta| {
                    if alerts == 0 {
                        return this;
                    }
                    let shake = (delta * std::f32::consts::TAU * 5.).sin() * 4. * (1. - delta);
                    this.left(px(shake))
                },
            );
            // Clicks land on the body only, not the room around it.
            let hit = div()
                .id("brainz-avatar-hit")
                .absolute()
                .left(px(BODY_CENTER.0 - 6. - BODY_RADII.0))
                .top(px(BODY_CENTER.1 - BODY_RADII.1))
                .w(px(BODY_RADII.0 * 2.))
                .h(px(BODY_RADII.1 * 2.))
                .rounded_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                .on_mouse_move(cx.listener(Self::drag))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.palette_open = !this.palette_open;
                        cx.notify();
                    }),
                );
            v_flex()
                .id("brainz-avatar-window")
                .size_full()
                .items_center()
                .on_key_down(|event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        cx.defer(crate::capture_menu::close_menu);
                    }
                })
                .child(
                    div()
                        .relative()
                        .w(px(84.))
                        .h(px(74. + AVATAR_HOP))
                        .child(character)
                        .child(hit)
                        .when(decisions > 0, |this| {
                            this.child(
                                div()
                                    .id("avatar-decisions")
                                    .aria_label(format!("Review {decisions} waiting decisions"))
                                    .absolute()
                                    .top(px(BADGE_TOP))
                                    .right(px(BADGE_RIGHT))
                                    .size(px(BADGE_SIZE))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(color)
                                    .bg(ink)
                                    .text_color(color)
                                    .text_size(px(11.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .occlude()
                                    .on_click(|_, window, cx| {
                                        let anchor = window.bounds();
                                        let display =
                                            window.display(cx).map(|display| display.id());
                                        cx.defer(move |cx| {
                                            crate::capture_menu::show_decisions(anchor, display, cx)
                                        });
                                    })
                                    .child(decisions.to_string()),
                            )
                        }),
                )
                .when(!self.palette_open, |this| {
                    this.child(presence_strip(status, cx.reduce_motion()))
                })
                .child(
                    v_flex()
                        .id("avatar-palette")
                        .on_mouse_down_out(cx.listener(
                            |this, event: &gpui::MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left {
                                    this.close_palette(window, cx);
                                }
                            },
                        ))
                        .w(px(86.))
                        .items_center()
                        .gap(px(2.))
                        .when(!self.palette_open, |this| this.invisible())
                        .child(h_flex().w_full().justify_between().children(
                            AVATAR_SHAPES.iter().enumerate().map(|(index, shape)| {
                                let chosen = index == selected_shape;
                                div()
                                    .id(("brainz-avatar-shape", index))
                                    .aria_label(shape.name)
                                    .w(px(14.))
                                    .h(px(17.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(chosen, |this| this.bg(rgb(0x3a3a35)))
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.pick_shape(index, cx)
                                        }),
                                    )
                                    .child(svg().path(shape.path).w(px(14.)).h(px(12.)).text_color(
                                        if chosen { color } else { rgb(0x9a9a92).into() },
                                    ))
                            }),
                        ))
                        .child(
                            h_flex()
                                .w_full()
                                .flex_wrap()
                                .justify_center()
                                .gap(px(2.))
                                .children(palette.swatches().enumerate().map(
                                    |(index, (name, swatch))| {
                                        div()
                                            .id(("brainz-avatar-color", index))
                                            .aria_label(name)
                                            .size(px(swatch_size))
                                            .rounded_full()
                                            .bg(rgb(swatch))
                                            .border_1()
                                            .border_color(if index == selected {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(0x55554f)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pick_color(index, cx)
                                            }))
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("brainz-avatar-hide")
                                .text_size(px(10.))
                                .line_height(px(13.))
                                .text_color(rgb(0x9a9a92))
                                .cursor_pointer()
                                .child("Hide avatar")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.palette_open = false;
                                    // Hiding closes this window, so do it once
                                    // the current update has finished.
                                    cx.defer(|cx| toggle_avatar(cx));
                                    cx.notify();
                                })),
                        ),
                )
        }
    }

    pub struct CaptureView {
        brain: std::path::PathBuf,
        editor: Entity<Editor>,
        focus_handle: FocusHandle,
        error: Option<String>,
        _activation: gpui::Subscription,
    }

    impl CaptureView {
        fn new(brain: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let editor = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text("Capture a thought…  Enter saves to Inbox", window, cx);
                editor
            });
            // Clicking away is the same as Escape: the box only lives while in use.
            let activation = cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    window.remove_window();
                } else if window.focused(cx).is_none() {
                    window.focus(&this.editor.focus_handle(cx), cx);
                }
            });
            Self {
                brain,
                editor,
                focus_handle: cx.focus_handle(),
                error: None,
                _activation: activation,
            }
        }

        fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
            let text = self.editor.read(cx).text(cx);
            if text.trim().is_empty() {
                window.remove_window();
                return;
            }
            match super::save_capture(&self.brain, &text) {
                Ok(()) => {
                    window.remove_window();
                    cx.defer(|cx| super::react(cx, super::Reaction::Wink));
                }
                Err(error) => {
                    self.error = Some(format!("Couldn't save to Inbox: {error:#}"));
                    cx.notify();
                }
            }
        }

        fn cancel(&mut self, _: &menu::Cancel, window: &mut Window, _: &mut Context<Self>) {
            window.remove_window();
        }
    }

    impl Focusable for CaptureView {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for CaptureView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let colors = cx.theme().colors();
            v_flex()
                .key_context("BrainzQuickCapture")
                .capture_any_mouse_down(crate::capture_menu::activate_on_press)
                .on_action(cx.listener(Self::confirm))
                .on_action(cx.listener(Self::cancel))
                // Escape in the text field is the editor's Cancel, which it
                // passes on when it has nothing of its own to cancel.
                .on_action(
                    cx.listener(|_, _: &editor::actions::Cancel, window, _| window.remove_window()),
                )
                .size_full()
                .justify_center()
                .px_4()
                .gap_1()
                .rounded_xl()
                .border_1()
                .border_color(colors.border)
                .bg(colors.elevated_surface_background)
                .shadow_lg()
                .child(
                    h_flex()
                        .gap_3()
                        .child(Icon::new(IconName::Pencil).color(Color::Accent))
                        .child(div().flex_1().child(self.editor.clone()))
                        .child(Label::new("⌃⌥N").size(LabelSize::Small).color(Color::Muted)),
                )
                .when_some(self.error.clone(), |this, error| {
                    this.child(Label::new(error).size(LabelSize::Small).color(Color::Error))
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn custom_avatar_colors_are_independent_of_other_shapes() -> Result<()> {
        let palette = |name: &str| {
            native::AVATAR_SHAPES
                .iter()
                .find(|shape| shape.name == name)
                .map(|shape| shape.palette)
                .ok_or_else(|| anyhow::anyhow!("missing avatar shape {name}"))
        };
        let pacman = palette("Pac-Man")?;
        assert_eq!(
            pacman.swatches().nth(pacman.index_for("")),
            Some(("Yellow", 0xffd72e))
        );
        assert_eq!(
            pacman.swatches().nth(pacman.index_for("Sky")),
            Some(("Sky", 0x7fb3d5))
        );
        let wrench = palette("Wrench")?;
        assert_ne!(wrench.file, pacman.file);
        assert_ne!(palette("Cloud")?.file, pacman.file);
        for saved in ["", "Unknown", "Orange\n"] {
            assert_eq!(
                wrench.swatches().nth(wrench.index_for(saved)),
                Some(("Orange", 0xf0572a))
            );
        }
        for name in ["Cloud", "Gumdrop", "Ghost", "Cat"] {
            let standard = palette(name)?;
            assert_eq!(standard.file, "avatar-color");
            assert_ne!(standard.file, wrench.file);
            assert_eq!(
                standard.swatches().nth(standard.index_for("Orange")),
                Some(("White", 0xf3f0e8))
            );
            for (color, rgb) in standard.swatches() {
                assert_eq!(
                    wrench.swatches().nth(wrench.index_for(color)),
                    Some((color, rgb))
                );
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_sudden_flick_jiggles_him_but_ordinary_movement_does_not() {
        use native::flick;
        // A normal glide of 40 points in 50 ms does nothing.
        assert_eq!(flick((0., 0.), (40., 0.)), None);
        // A fast flick up and to the right points that way.
        let (x, y) = flick((0., 0.), (150., -150.)).unwrap();
        assert!(x > 0.6 && y < -0.6);
        // Straight up.
        assert_eq!(flick((10., 300.), (10., 0.)), Some((0., -1.)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn body_and_visible_decision_badge_take_clicks() {
        use native::{over_avatar, over_body, over_presence};
        assert!(!over_presence(48., 99., 0));
        assert!(over_presence(48., 99., 1));
        assert!(!over_presence(10., 99., 1));
        assert!(over_presence(10., 99., 5));
        assert!(!over_presence(48., 127., 2));
        assert!(!over_avatar(79., 20., false));
        assert!(over_avatar(79., 20., true));
        assert!(!over_avatar(87., 20., true));
        assert!(!over_avatar(79., 14., true));
        // The middle of him, and just inside each side.
        assert!(over_body(48., 48.5));
        assert!(over_body(14., 48.5));
        assert!(over_body(82., 48.5));
        // The window's corners, the hop room above him and the palette
        // room below him all let clicks through.
        assert!(!over_body(2., 2.));
        assert!(!over_body(94., 140.));
        assert!(!over_body(48., 10.));
        assert!(!over_body(48., 100.));
        // The corners of his bounding box are not him either.
        assert!(!over_body(13., 19.));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn arm_reaches_out_puffs_then_draws_back() {
        use native::{arm_reach, puff_progress};
        let reach = ARM_REACH.as_secs_f32();
        let puffed = reach + ARM_PUFF.as_secs_f32();
        let done = puffed + ARM_RETRACT.as_secs_f32();
        // At rest before and after the pop.
        assert_eq!(arm_reach(0.), 0.);
        assert_eq!(arm_reach(done), 0.);
        // Out by the time the reach ends, and held through the puff.
        assert!((arm_reach(reach) - 1.).abs() < 1e-6);
        assert_eq!(arm_reach(reach + ARM_PUFF.as_secs_f32() / 2.), 1.);
        // Drawing back is gradual, not a snap.
        let drawing_back = arm_reach(puffed + ARM_RETRACT.as_secs_f32() / 2.);
        assert!(drawing_back > 0. && drawing_back < 1.);
        // Reaching out never goes backwards.
        let steps: Vec<f32> = (0..=40).map(|step| arm_reach(step as f32 / 100.)).collect();
        assert!(steps.windows(2).all(|pair| pair[1] >= pair[0]));
        // The puff plays only between the reach and the end of the puff.
        assert_eq!(puff_progress(reach - 0.01), None);
        assert!(puff_progress(reach).unwrap().abs() < 1e-6);
        assert!((puff_progress(reach + ARM_PUFF.as_secs_f32() / 2.).unwrap() - 0.5).abs() < 1e-4);
        assert_eq!(puff_progress(puffed), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn avatar_dances_only_while_a_sticky_pops() {
        use native::{dance_bounce, dance_squash, sparkles};
        let pop = (ARM_REACH + ARM_PUFF + ARM_RETRACT).as_secs_f32();
        // Still at the start of a pop, then bouncing within its height.
        assert_eq!(dance_bounce(0.), 0.);
        assert!((0..=20).all(|step| {
            let bounce = dance_bounce(pop * step as f32 / 20.);
            (0. ..=13.).contains(&bounce)
        }));
        assert!(dance_squash(0.).abs() <= 0.3 + 1e-6);
        // Sparkles stay within the character and vanish when the dance does.
        for (x, y, opacity) in sparkles(0.4, 1.) {
            assert!((0. ..=84.).contains(&x) && (0. ..=74.).contains(&y));
            assert!((0. ..=1.).contains(&opacity));
        }
        assert!(
            sparkles(0.4, 0.)
                .iter()
                .all(|(_, _, opacity)| *opacity == 0.)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn avatar_takes_turns_at_its_tricks() {
        use native::{AVATAR_HOP_FOR_TESTS, TRICKS, Trick, trick, trick_at};
        let rest = trick(10.);
        assert!(rest.turn == 1. && rest.hop == 0. && rest.squash == 0. && rest.arm == 0.);
        // The first turn is a spin: back showing, high in the air.
        let spin = trick(39.35);
        assert!(spin.spin && spin.turn < -0.9 && spin.hop > 11., "{spin:?}");
        // The crouch squashes before the jump.
        assert!(trick(38.8).squash > 0.5);
        // Then a wave hello, then a forward flip.
        assert_eq!(trick_at(79.).map(|(trick, _)| trick), Some(Trick::Wave));
        assert!(trick(79.).arm > 0.9);
        let flip = trick(119.35);
        assert!(!flip.spin && flip.turn < -0.9, "{flip:?}");
        assert_eq!(trick(121.), trick(10.));
        // Every trick comes round, and none leaves the window or turns
        // the body inside out.
        let period = 40.;
        let seen: Vec<_> = (0..TRICKS.len())
            .filter_map(|turn| trick_at(turn as f32 * period + period - 0.05))
            .map(|(trick, _)| trick)
            .collect();
        assert_eq!(seen, TRICKS.to_vec());
        for step in 0..(TRICKS.len() * 400) {
            let pose = trick(step as f32 * 0.7);
            assert!(
                (-1e-3..=AVATAR_HOP_FOR_TESTS + 1e-3).contains(&pose.hop),
                "{pose:?}"
            );
            assert!((-1. ..=1.).contains(&pose.squash), "{pose:?}");
            assert!((0. ..=1.).contains(&pose.shut) && (0. ..=1.).contains(&pose.arm));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn wrench_twirls_twice_and_ratchets_instead_of_wobbling() {
        use native::{AVATAR_HOP_FOR_TESTS, Trick, trick, trick_at, trick_for};
        // Between tricks it rests like the others.
        assert_eq!(trick_for(10., true), trick(10.));
        // The twirl shows its back twice in the air: two full turns.
        let backs = (0..200)
            .map(|step| trick_for(38.7 + step as f32 * 0.0065, true).turn < -0.9)
            .collect::<Vec<_>>();
        let turns = backs.windows(2).filter(|pair| !pair[0] && pair[1]).count();
        assert_eq!(turns, 2, "{backs:?}");
        // Where the others wobble like jelly, it cranks round and snaps back.
        let jelly = 3. * 40. + 39.;
        assert_eq!(trick_at(jelly).map(|(trick, _)| trick), Some(Trick::Jelly));
        let length = 1.4;
        let start = jelly + 1. - length;
        let wound = trick_for(start + length * 0.22, true);
        let snapped = trick_for(start + length * 0.28, true);
        assert!(
            wound.spin && wound.side < -0.5 && snapped.side.abs() < 0.05,
            "{wound:?} {snapped:?}"
        );
        for step in 0..(10 * 400) {
            let pose = trick_for(step as f32 * 0.7, true);
            assert!(
                (-1e-3..=AVATAR_HOP_FOR_TESTS + 1e-3).contains(&pose.hop),
                "{pose:?}"
            );
            assert!((-1. ..=1.).contains(&pose.squash), "{pose:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn avatar_looks_around_the_room() {
        use native::look;
        assert_eq!(look(3.), (0., 0.));
        assert!(look(4.8).0 < -0.99);
        let (x, y) = look(8.6);
        assert!(x > 0.6 && y < -0.6, "{x} {y}");
        assert!(look(13.4).0 < -0.9 && look(14.4).0 > 0.9);
        assert!(look(17.8).0 > 0.99);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn idle_beats_are_occasional_and_vary() {
        use native::{IdleBeat, beat_strength, idle_beat};
        let beats: Vec<_> = (0..60).map(idle_beat).collect();
        let quiet = beats.iter().filter(|beat| beat.is_none()).count();
        assert!(quiet > 0 && quiet < beats.len() / 2, "{quiet} quiet loops");
        assert!(beats.contains(&Some(IdleBeat::Hop)));
        assert!(beats.contains(&Some(IdleBeat::Wiggle)));
        assert!(beats.contains(&Some(IdleBeat::Glance)));
        assert_eq!(beat_strength(IdleBeat::Hop, 0.), 0.);
        assert!(beat_strength(IdleBeat::Wiggle, 16.8) > 0.99);
    }

    #[test]
    fn eyes_follow_a_nearby_pointer_only() {
        use native::cursor_look;
        assert_eq!(cursor_look(0., 0.), None);
        assert_eq!(cursor_look(1000., 0.), None);
        let (x, y) = cursor_look(-200., 0.).expect("close enough to look");
        assert!(x < -0.99 && y.abs() < 1e-6);
        let (x, y) = cursor_look(0., 70.).expect("close enough to look");
        assert!(x.abs() < 1e-6 && (y - 0.5).abs() < 1e-6);
    }

    use chrono::TimeZone as _;

    fn at(day: u32, hour: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 10, day, hour, 5, 0).unwrap()
    }

    #[test]
    fn captures_start_an_inbox_and_group_by_day() {
        let first = append_capture("", "Call  Sam\nabout rent", at(22, 9));
        assert_eq!(
            first,
            "# Inbox\n\n## 2026-10-22\n\n- Call Sam about rent · 9:05 AM\n"
        );
        let second = append_capture(&first, "Buy stamps", at(22, 15));
        assert_eq!(
            second,
            "# Inbox\n\n## 2026-10-22\n\n- Call Sam about rent · 9:05 AM\n- Buy stamps · 3:05 PM\n"
        );
        let next_day = append_capture(&second, "Book flights", at(23, 8));
        assert!(
            next_day
                .ends_with("- Buy stamps · 3:05 PM\n\n## 2026-10-23\n\n- Book flights · 8:05 AM\n")
        );
    }

    #[test]
    fn a_days_list_grows_before_the_next_heading() {
        let existing =
            "# Inbox\n\n## 2026-10-22\n\n- First · 9:05 AM\n\n## Someday\n\n- Learn piano\n";
        assert_eq!(
            append_capture(existing, "Second", at(22, 10)),
            "# Inbox\n\n## 2026-10-22\n\n- First · 9:05 AM\n- Second · 10:05 AM\n\n## Someday\n\n- Learn piano\n"
        );
    }
}
