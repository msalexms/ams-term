//! Small Windows-only window effects.

/// Sets whole-window opacity (1.0 = opaque). No-op on other platforms.
#[cfg(windows)]
pub fn set_window_opacity(alpha: f32) {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GW_OWNER, GetWindow, GetWindowLongW, GetWindowThreadProcessId,
        IsWindowVisible, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongW, WS_EX_LAYERED,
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
        let mut hwnd = FOUND.load(Ordering::Relaxed) as HWND;
        if hwnd.is_null() {
            EnumWindows(Some(visit), 0);
            hwnd = FOUND.load(Ordering::Relaxed) as HWND;
        }
        if hwnd.is_null() {
            return;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if alpha >= 0.995 {
            if ex & WS_EX_LAYERED != 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as i32);
            }
        } else {
            if ex & WS_EX_LAYERED == 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
            }
            let a = (alpha.clamp(0.3, 1.0) * 255.0).round() as u8;
            SetLayeredWindowAttributes(hwnd, 0, a, LWA_ALPHA);
        }
    }
}

#[cfg(not(windows))]
pub fn set_window_opacity(_alpha: f32) {}
