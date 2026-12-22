//! Notices calls Brainz isn't recording. macOS lists which apps are using
//! the microphone; when a call app has held it for a few seconds, the avatar
//! offers to record. Reading the list needs no permission and no helper
//! process, so polling it is cheap.

use super::*;

/// How often the microphone users are read, stretched while saving power.
const POLL: Duration = Duration::from_secs(3);
/// A call app must hold the mic this long, so a quick voice memo or
/// dictation doesn't trigger the offer.
const SETTLE: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct LiveCall {
    pub key: String,
    pub app: &'static str,
}

/// The call app a bundle id belongs to, by the name people call it.
fn call_app(bundle: &str) -> Option<&'static str> {
    const APPS: &[(&str, &str)] = &[
        ("us.zoom.", "Zoom"),
        ("com.microsoft.teams", "Teams"),
        ("com.apple.FaceTime", "FaceTime"),
        ("com.tinyspeck.slackmacgap", "Slack"),
        ("com.hnc.Discord", "Discord"),
        ("com.cisco.webex", "Webex"),
        ("Cisco-Systems.Spark", "Webex"),
        ("net.whatsapp.WhatsApp", "WhatsApp"),
        ("com.google.Chrome", "your browser"),
        ("com.apple.Safari", "your browser"),
        ("com.apple.WebKit", "your browser"),
        ("company.thebrowser.", "your browser"),
        ("com.microsoft.edgemac", "your browser"),
        ("org.mozilla.firefox", "your browser"),
        ("com.brave.Browser", "your browser"),
    ];
    APPS.iter()
        .find(|(prefix, _)| bundle.starts_with(prefix))
        .map(|(_, name)| *name)
}

/// The first call app among the processes using the microphone.
fn current_call(bundles: &[String]) -> Option<&'static str> {
    bundles.iter().find_map(|bundle| call_app(bundle))
}

pub(super) fn init(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut held: Option<(&'static str, Instant)> = None;
        loop {
            let bundles = cx
                .background_spawn(async { microphone::users().log_err().unwrap_or_default() })
                .await;
            let app = current_call(&bundles);
            held = match (app, held) {
                (Some(app), Some((previous, since))) if previous == app => Some((app, since)),
                (Some(app), _) => Some((app, Instant::now())),
                (None, _) => None,
            };
            let live = held
                .filter(|(_, since)| since.elapsed() >= SETTLE)
                .map(|(app, since)| LiveCall {
                    // Per call, so Not now only quiets this one.
                    key: format!("live-call:{app}:{:?}", since),
                    app,
                });
            cx.update(|cx| {
                let state = cx.default_global::<MenuState>();
                if state.live_call != live {
                    state.live_call = live;
                    sync_notice(cx);
                }
            });
            cx.background_executor()
                .timer(crate::power::interval(POLL))
                .await;
        }
    })
    .detach();
}

/// Bundle ids of processes reading from any microphone, other than Brainz.
pub(crate) mod microphone {
    use anyhow::{Result, ensure};
    use std::ffi::c_void;

    #[repr(C)]
    struct PropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    const SYSTEM_OBJECT: u32 = 1;
    const SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
    const PROCESS_LIST: u32 = u32::from_be_bytes(*b"prs#");
    const PROCESS_BUNDLE_ID: u32 = u32::from_be_bytes(*b"pbid");
    const PROCESS_RUNNING_INPUT: u32 = u32::from_be_bytes(*b"piri");
    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyDataSize(
            object: u32,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
        ) -> i32;
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringGetCString(
            string: *const c_void,
            buffer: *mut u8,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(object: *const c_void);
    }

    fn address(selector: u32) -> PropertyAddress {
        PropertyAddress {
            selector,
            scope: SCOPE_GLOBAL,
            element: 0,
        }
    }

    fn processes() -> Result<Vec<u32>> {
        let address = address(PROCESS_LIST);
        let mut size = 0u32;
        // SAFETY: valid pointers to a property address and a size out-parameter.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(SYSTEM_OBJECT, &address, 0, std::ptr::null(), &mut size)
        };
        ensure!(status == 0, "listing audio processes failed ({status})");
        let mut ids = vec![0u32; size as usize / std::mem::size_of::<u32>()];
        let mut size = (ids.len() * std::mem::size_of::<u32>()) as u32;
        // SAFETY: `ids` holds `size` bytes, as CoreAudio reported.
        let status = unsafe {
            AudioObjectGetPropertyData(
                SYSTEM_OBJECT,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                ids.as_mut_ptr().cast(),
            )
        };
        ensure!(status == 0, "listing audio processes failed ({status})");
        ids.truncate(size as usize / std::mem::size_of::<u32>());
        Ok(ids)
    }

    fn running_input(process: u32) -> bool {
        let address = address(PROCESS_RUNNING_INPUT);
        let mut running = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: the property is a UInt32 and `running` is one.
        let status = unsafe {
            AudioObjectGetPropertyData(
                process,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                (&mut running as *mut u32).cast(),
            )
        };
        status == 0 && running != 0
    }

    fn bundle_id(process: u32) -> Option<String> {
        let address = address(PROCESS_BUNDLE_ID);
        let mut string: *const c_void = std::ptr::null();
        let mut size = std::mem::size_of::<*const c_void>() as u32;
        // SAFETY: the property is a CFStringRef we own and release below.
        let status = unsafe {
            AudioObjectGetPropertyData(
                process,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                (&mut string as *mut *const c_void).cast(),
            )
        };
        if status != 0 || string.is_null() {
            return None;
        }
        let mut buffer = [0u8; 256];
        // SAFETY: `buffer` is writable for its length; `string` is a live CFString.
        let copied = unsafe {
            let copied =
                CFStringGetCString(string, buffer.as_mut_ptr(), buffer.len() as isize, UTF8);
            CFRelease(string);
            copied
        };
        if copied == 0 {
            return None;
        }
        let end = buffer.iter().position(|byte| *byte == 0)?;
        std::str::from_utf8(buffer.get(..end)?)
            .ok()
            .map(str::to_owned)
    }

    pub(crate) fn users() -> Result<Vec<String>> {
        Ok(processes()?
            .into_iter()
            .filter(|process| running_input(*process))
            .filter_map(bundle_id)
            .filter(|bundle| !bundle.starts_with("app.brainz") && !bundle.contains("brainz"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_apps_are_named_and_others_ignored() {
        assert_eq!(call_app("us.zoom.xos"), Some("Zoom"));
        assert_eq!(call_app("com.google.Chrome.helper"), Some("your browser"));
        assert_eq!(call_app("com.apple.VoiceMemos"), None);
        assert_eq!(
            current_call(&["com.apple.VoiceMemos".into(), "com.microsoft.teams2".into()]),
            Some("Teams")
        );
        assert_eq!(current_call(&[]), None);
    }

    #[test]
    fn reading_microphone_users_never_fails_on_this_mac() {
        assert!(microphone::users().is_ok());
    }
}
