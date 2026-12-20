//! Small Windows-only window effects.

#[cfg(windows)]
fn own_window() -> windows_sys::Win32::Foundation::HWND {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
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
        if !hwnd.is_null() && IsWindow(hwnd) != 0 && IsWindowVisible(hwnd) != 0 {
            return hwnd;
        }
        FOUND.store(0, Ordering::Relaxed);
        EnumWindows(Some(visit), 0);
        FOUND.load(Ordering::Relaxed) as HWND
    }
}

/// Applies or disables Windows 11 Acrylic (`DWMWA_SYSTEMBACKDROP_TYPE = 3`) with a Windows 10
/// fallback (`SetWindowCompositionAttribute` `ACCENT_ENABLE_ACRYLICBLURBEHIND`).
/// Returns `false` if the app HWND does not exist yet so the caller retries next frame.
#[cfg(windows)]
pub fn set_frosted_backdrop(on: bool, is_dark: bool) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::Controls::MARGINS;

    let hwnd = own_window();
    if hwnd.is_null() {
        return false;
    }

    // 1 = DWMSBT_NONE, 3 = DWMSBT_TRANSIENTWINDOW (Acrylic blur-behind).
    let backdrop: i32 = if on { 3 } else { 1 };
    let dark: i32 = if is_dark { 1 } else { 0 };
    let margins = MARGINS {
        cxLeftWidth: if on { -1 } else { 0 },
        cxRightWidth: if on { -1 } else { 0 },
        cyTopHeight: if on { -1 } else { 0 },
        cyBottomHeight: if on { -1 } else { 0 },
    };

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const i32 as *const _,
            4,
        );
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        // The window is frameless (custom title bar); ask Windows 11 for its rounded corners
        // anyway (DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2).
        let round: i32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, 33, &round as *const i32 as *const _, 4);
        let hr = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            &backdrop as *const i32 as *const _,
            4,
        );
        if hr != 0 {
            apply_legacy_acrylic_fallback(hwnd, on, is_dark);
        }
    }
    true
}

#[cfg(windows)]
unsafe fn apply_legacy_acrylic_fallback(
    hwnd: windows_sys::Win32::Foundation::HWND,
    on: bool,
    is_dark: bool,
) {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(lpModuleName: *const i8) -> *mut c_void;
        fn GetProcAddress(hModule: *mut c_void, lpProcName: *const i8) -> *const c_void;
    }
    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }
    type SetWcaFn = unsafe extern "system" fn(
        windows_sys::Win32::Foundation::HWND,
        *mut WindowCompositionAttribData,
    ) -> i32;

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_DISABLED: u32 = 0;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

    unsafe {
        let user32 = GetModuleHandleA(c"user32.dll".as_ptr());
        if user32.is_null() {
            return;
        }
        let proc = GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr());
        if proc.is_null() {
            return;
        }
        let set_wca: SetWcaFn = std::mem::transmute(proc);
        let mut policy = AccentPolicy {
            accent_state: if on { ACCENT_ENABLE_ACRYLICBLURBEHIND } else { ACCENT_DISABLED },
            accent_flags: if on { 2 } else { 0 },
            // Format AABBGGRR.
            gradient_color: if on {
                if is_dark { 0x9922_1612 } else { 0xA0F0_E8E4 }
            } else {
                0
            },
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: &mut policy as *mut AccentPolicy as *mut c_void,
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = set_wca(hwnd, &mut data);
    }
}

#[cfg(not(windows))]
pub fn set_frosted_backdrop(_on: bool, _is_dark: bool) -> bool {
    true
}
