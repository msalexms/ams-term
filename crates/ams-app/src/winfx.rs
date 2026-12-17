//! Small Windows-only window effects.

#[cfg(windows)]
fn own_window() -> windows_sys::Win32::Foundation::HWND {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
    };

    static FOUND: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn visit(hwnd: HWND, _: LPARAM) -> i32 {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == GetCurrentProcessId()
                && IsWindowVisible(hwnd) != 0
                && GetWindow(hwnd, GW_OWNER).is_null()
            {
                FOUND.store(hwnd as isize, Ordering::Relaxed);
                return 0; // stop
            }
        }
        1
    }

    unsafe {
        let hwnd = FOUND.load(Ordering::Relaxed) as HWND;
        if !hwnd.is_null() {
            return hwnd;
        }
        EnumWindows(Some(visit), 0);
        FOUND.load(Ordering::Relaxed) as HWND
    }
}

/// Turns the Windows 11 acrylic backdrop behind the window on or off. The window itself must be
/// transparent for it to show; on older Windows this quietly does nothing.
#[cfg(windows)]
pub fn set_frosted_backdrop(on: bool) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    use windows_sys::Win32::UI::Controls::MARGINS;
    let hwnd = own_window();
    if hwnd.is_null() {
        return;
    }
    // 1 = none, 3 = acrylic ("transient window").
    let backdrop: i32 = if on { 3 } else { 1 };
    let dark: i32 = 1;
    let margins = MARGINS {
        cxLeftWidth: if on { -1 } else { 0 },
        cxRightWidth: if on { -1 } else { 0 },
        cyTopHeight: if on { -1 } else { 0 },
        cyBottomHeight: if on { -1 } else { 0 },
    };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const i32 as *const _,
            4,
        );
        DwmExtendFrameIntoClientArea(hwnd, &margins);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            &backdrop as *const i32 as *const _,
            4,
        );
    }
}

#[cfg(not(windows))]
pub fn set_frosted_backdrop(_on: bool) {}
