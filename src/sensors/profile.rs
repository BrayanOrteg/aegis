//! Windows' power setting, named as `powerprofilesctl` names them on Linux.

use super::Dll;
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::System::Power::PowerGetActiveScheme;
use windows_sys::core::GUID;

/// Windows 11's power mode (Settings > Power) sits on top of the plan; the
/// plan answers when the mode is the neutral one.
pub fn current() -> Option<&'static str> {
    overlay().and_then(name).or_else(|| {
        let mut p: *mut GUID = null_mut();
        if unsafe { PowerGetActiveScheme(null_mut(), &mut p) } != 0 || p.is_null() {
            return None;
        }
        let plan = unsafe { *p }.data1;
        unsafe { LocalFree(p.cast()) };
        name(plan)
    })
}

/// Not in the SDK's headers, so it may be missing.
fn overlay() -> Option<u32> {
    type Get = unsafe extern "system" fn(*mut GUID) -> u32;
    static GET: OnceLock<Option<(Dll, Get)>> = OnceLock::new();
    let (_, get) = GET
        .get_or_init(|| {
            let dll = Dll::system("powrprof.dll")?;
            let get = unsafe { dll.get(c"PowerGetActualOverlayScheme") }?;
            Some((dll, get))
        })
        .as_ref()?;
    let mut id = GUID::from_u128(0);
    (unsafe { get(&mut id) } == 0).then_some(id.data1)
}

/// By the first field of Windows' own GUIDs. A custom plan has no name here.
fn name(guid: u32) -> Option<&'static str> {
    match guid {
        0xa1841308 | 0x961cc777 => Some("power-saver"),
        0x381b4222 => Some("balanced"),
        // high performance, ultimate performance, "best performance" mode
        0x8c5e7fda | 0xe9a42b02 | 0xded574b5 => Some("performance"),
        _ => None,
    }
}
