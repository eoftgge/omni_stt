use super::TrayStatus;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, TranslateMessage, WM_APP,
};

/// Thread message with the new status; WPARAM is its index in `TrayStatus::ALL`.
/// The menu lives on the tray thread and cannot be touched from any other.
const WM_TRAY_STATUS: u32 = WM_APP + 1;

pub fn current_thread() -> u32 {
    unsafe { GetCurrentThreadId() }
}

/// False when the message could not be queued, for instance because the tray
/// thread is gone.
pub fn post_status(thread: u32, status: TrayStatus) -> bool {
    unsafe { PostThreadMessageW(thread, WM_TRAY_STATUS, status as usize, 0) != 0 }
}

pub fn run(mut on_status: impl FnMut(TrayStatus)) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            // Thread messages have no window to be dispatched to.
            if msg.hwnd.is_null() && msg.message == WM_TRAY_STATUS {
                if let Some(status) = TrayStatus::ALL.get(msg.wParam) {
                    on_status(*status);
                }
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
