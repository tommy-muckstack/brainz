use std::{ffi::CString, os::unix::ffi::OsStrExt, sync::OnceLock};

type Register = extern "C" fn(u32, u32, u32) -> bool;
type Receive = extern "C" fn(*const u8, usize) -> bool;
type Dispatch = unsafe extern "C" fn(u32, *const u8, usize, Register, Receive) -> bool;
pub(crate) const RETURN_FOCUS: u32 = 6;
pub(crate) const PRESENTING: u32 = 7;
pub(crate) const KEEP_AWAKE: u32 = 8;

pub(crate) const INIT: u32 = 0;
pub(crate) const TOOLS: u32 = 1;
pub(crate) const PROJECT: u32 = 2;
pub(crate) const RESUME: u32 = 3;
pub(crate) const UNPIN: u32 = 4;
pub(crate) const PRESENT: u32 = 5;
const FONT: u32 = 9;
pub(crate) const FIRST_KEY: u32 = 1000;

fn load() -> Option<Dispatch> {
    let path = std::env::current_exe()
        .ok()?
        .parent()?
        .join("../Frameworks/BrainzDesktop.dylib");
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: the matching Swift entry point is bundled and signed with Brainz.
    // Keep it loaded for the app lifetime, including AppKit callbacks after panel close.
    unsafe {
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW);
        if handle.is_null() {
            return None;
        }
        let symbol = libc::dlsym(handle, c"brainz_desktop".as_ptr());
        if symbol.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*mut libc::c_void, Dispatch>(symbol))
    }
}

/// Sends Quick Tools the user's UI font, so its panels match the rest of Brainz.
pub(crate) fn sync_font(cx: &gpui::App) {
    use settings::Settings as _;
    let family = &theme_settings::ThemeSettings::get_global(cx).ui_font.family;
    if !family.is_empty() && family.len() <= 128 {
        dispatch(FONT, family.as_bytes());
    }
}

pub(crate) fn dispatch(action: u32, payload: &[u8]) -> bool {
    static ENTRY: OnceLock<Option<Dispatch>> = OnceLock::new();
    if unsafe { libc::pthread_main_np() } == 0 || payload.len() > 8192 {
        return false;
    }
    let Some(entry) = ENTRY.get_or_init(load) else {
        return false;
    };
    // SAFETY: Swift copies the bounded payload synchronously on the main thread.
    unsafe {
        entry(
            action,
            payload.as_ptr(),
            payload.len(),
            crate::quick_capture::register_layout_key,
            crate::capture_menu::quick_actions::receive,
        )
    }
}

pub(crate) fn related_labels(strings: &[String]) -> u32 {
    type Related = unsafe extern "C" fn(*const u8, usize) -> u32;
    static ENTRY: OnceLock<Option<Related>> = OnceLock::new();
    let Some(entry) = ENTRY.get_or_init(|| {
        let path = std::env::current_exe()
            .ok()?
            .parent()?
            .join("../Frameworks/BrainzDesktop.dylib");
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: only look up the function in the already loaded signed library.
        unsafe {
            let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOLOAD | libc::RTLD_NOW);
            if handle.is_null() {
                return None;
            }
            let symbol = libc::dlsym(handle, c"brainz_related_labels".as_ptr());
            if symbol.is_null() {
                return None;
            }
            Some(std::mem::transmute::<*mut libc::c_void, Related>(symbol))
        }
    }) else {
        return 0;
    };
    let Ok(data) = serde_json::to_vec(strings) else {
        return 0;
    };
    // SAFETY: the library copies the data before the synchronous call ends.
    unsafe { entry(data.as_ptr(), data.len()) }
}
