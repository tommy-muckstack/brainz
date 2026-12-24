//! Whether the Mac is saving power: running on battery or in Low Power Mode.
//! Background loops and idle animations slow down while it is, so Brainz
//! sitting quietly in the corner costs less battery.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::App;

static SAVING: AtomicBool = AtomicBool::new(false);

/// How often the power state is checked again.
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// How much slower background work runs while saving power.
const SLOWDOWN: u32 = 3;

/// Starts watching the power state.
pub fn init(cx: &mut App) {
    let executor = cx.background_executor().clone();
    executor
        .spawn({
            let executor = executor.clone();
            async move {
                loop {
                    SAVING.store(read_saving(), Ordering::Relaxed);
                    executor.timer(CHECK_EVERY).await;
                }
            }
        })
        .detach();
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum Activity {
    Recording = 1,
    Crew = 2,
    Agent = 3,
}

#[cfg(target_os = "macos")]
impl Activity {
    pub(crate) fn set(self, active: bool) -> bool {
        crate::desktop::dispatch(crate::desktop::KEEP_AWAKE, &[self as u8, u8::from(active)])
    }
}

#[cfg(target_os = "macos")]
pub fn agent_activity(cx: &mut App) -> Option<gpui::ActivityGuard> {
    if !Activity::Agent.set(true) {
        return None;
    }
    // The guard is Send, but AppKit needs the matching release on the main thread.
    let (release, released) = futures::channel::oneshot::channel::<()>();
    cx.spawn(async move |_| {
        if released.await.is_err() {
            Activity::Agent.set(false);
        }
    })
    .detach();
    Some(gpui::ActivityGuard::new(move || drop(release)))
}

/// True on battery power or in Low Power Mode.
pub fn saving() -> bool {
    SAVING.load(Ordering::Relaxed)
}

/// `interval`, stretched while the Mac is saving power.
pub fn interval(interval: Duration) -> Duration {
    if saving() {
        interval * SLOWDOWN
    } else {
        interval
    }
}

/// The frame rate for an idle, decorative animation: smooth enough to look
/// alive, without redrawing at the display's full refresh rate.
pub fn idle_fps() -> f32 {
    if saving() { 12. } else { 30. }
}

#[cfg(target_os = "macos")]
#[allow(clippy::disallowed_methods)]
fn read_saving() -> bool {
    use objc::{class, msg_send, sel, sel_impl};
    // SAFETY: NSProcessInfo is always available and this is a plain getter.
    let low_power: bool = unsafe {
        let info: cocoa::base::id = msg_send![class!(NSProcessInfo), processInfo];
        let enabled: cocoa::base::BOOL = msg_send![info, isLowPowerModeEnabled];
        enabled == cocoa::base::YES
    };
    if low_power {
        return true;
    }
    // `pmset -g ps` names the source the Mac is drawing from.
    std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "ps"])
        .output()
        .ok()
        .is_some_and(|output| String::from_utf8_lossy(&output.stdout).contains("'Battery Power'"))
}

#[cfg(not(target_os = "macos"))]
fn read_saving() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_stretch_only_while_saving() {
        SAVING.store(false, Ordering::Relaxed);
        assert_eq!(interval(Duration::from_secs(20)), Duration::from_secs(20));
        assert_eq!(idle_fps(), 30.);
        SAVING.store(true, Ordering::Relaxed);
        assert_eq!(interval(Duration::from_secs(20)), Duration::from_secs(60));
        assert_eq!(idle_fps(), 12.);
        SAVING.store(false, Ordering::Relaxed);
    }
}
