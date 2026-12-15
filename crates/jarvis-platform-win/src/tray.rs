use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::mpsc::Sender,
};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW,
            DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
            GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, KillTimer, LoadIconW,
            PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
            SetForegroundWindow, SetTimer, SetWindowLongPtrW, TrackPopupMenu, TranslateMessage,
            UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, HICON, IDI_APPLICATION,
            LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, SM_CYSMICON,
            TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
            WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE, WM_NULL, WM_RBUTTONUP,
            WM_TIMER, WNDCLASSEXW,
        },
    },
};

use crate::{wide, win32, PlatformError};

const JARVIS_ICO: &[u8] = include_bytes!("../../../assets/jarvis.ico");

const TRAY_MESSAGE: u32 = WM_APP + 1;
const OPEN: usize = 1;
const SCAN: usize = 2;
const QUIT: usize = 3;

#[derive(Debug, Clone, Copy)]
pub enum TrayAction {
    OpenPanel,
    ScanCleaner,
    Quit,
}

struct TrayContext {
    actions: Sender<TrayAction>,
    taskbar_created: u32,
    icon: HICON,
}

struct TrayWindow {
    data: NOTIFYICONDATAW,
    added: bool,
    owned_icon: bool,
}

impl TrayWindow {
    fn try_add(&mut self) -> bool {
        if self.added {
            return true;
        }
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data) } != 0;
        if ok {
            self.added = true;
        }
        ok
    }
}

impl Drop for TrayWindow {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                Shell_NotifyIconW(NIM_DELETE, &self.data);
            }
            if self.owned_icon && !self.data.hIcon.is_null() {
                DestroyIcon(self.data.hIcon);
            }
            KillTimer(self.data.hWnd, 1);
            DestroyWindow(self.data.hWnd);
        }
    }
}

pub fn run(
    actions: Sender<TrayAction>,
    should_stop: impl Fn() -> bool,
) -> Result<(), PlatformError> {
    unsafe {
        let class = wide("JarvisDaemonTray");
        let module = GetModuleHandleW(null());
        if module.is_null() {
            return Err(win32("GetModuleHandleW"));
        }
        let wnd_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&wnd_class) == 0 {
            return Err(win32("RegisterClassExW"));
        }

        let (icon, owned_icon) = match load_embedded_tray_icon() {
            Some(custom) => (custom, true),
            None => (LoadIconW(null_mut(), IDI_APPLICATION), false),
        };
        let mut context = TrayContext {
            actions,
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            icon,
        };
        let result = (|| {
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                wide("Jarvis").as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                (&mut context as *mut TrayContext).cast(),
            );
            if window.is_null() {
                if owned_icon && !icon.is_null() {
                    DestroyIcon(icon);
                }
                return Err(win32("CreateWindowExW"));
            }
            let mut tray = TrayWindow {
                data: icon_data(window, icon),
                added: false,
                owned_icon,
            };
            // Retry tray registration transiently if Explorer's taskbar is busy or not ready yet;
            // never tear down the Named Pipe daemon solely because the shell tray is unavailable.
            let mut retry_ticks: u32 = 0;
            if !tray.try_add() {
                eprintln!(
                    "Jarvis tray: initial Shell_NotifyIconW(NIM_ADD) deferred ({}); continuing headless/retrying",
                    win32("Shell_NotifyIconW")
                );
            }
            if SetTimer(window, 1, 100, None) == 0 {
                return Err(win32("SetTimer"));
            }
            let mut message: MSG = zeroed();
            while !should_stop() {
                match GetMessageW(&mut message, null_mut(), 0, 0) {
                    -1 => return Err(win32("GetMessageW")),
                    0 => break,
                    _ => {
                        if message.message == WM_TIMER {
                            if !tray.added && retry_ticks < 30 {
                                retry_ticks += 1;
                                if retry_ticks.is_multiple_of(10) {
                                    let _ = tray.try_add();
                                }
                            }
                        } else {
                            TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            }
            Ok(())
        })();
        UnregisterClassW(class.as_ptr(), module);
        result
    }
}

fn select_ico_frame(ico: &[u8], desired: i32) -> Option<&[u8]> {
    if ico.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if count == 0 || ico.len() < 6 + count * 16 {
        return None;
    }
    let desired = desired.clamp(16, 256) as u32;
    let mut best: Option<(u32, usize, usize)> = None;
    for idx in 0..count {
        let base = 6 + idx * 16;
        let dim = match ico[base] {
            0 => 256u32,
            n => u32::from(n),
        };
        let bytes_len = u32::from_le_bytes(ico[base + 8..base + 12].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(ico[base + 12..base + 16].try_into().ok()?) as usize;
        if offset.checked_add(bytes_len).is_none_or(|end| end > ico.len()) {
            continue;
        }
        // Prefer the smallest frame >= desired for crisp HiDPI downscaling; fallback to closest.
        let score = if dim >= desired {
            dim - desired
        } else {
            1000 + (desired - dim)
        };
        if best.is_none_or(|(best_score, _, _)| score < best_score) {
            best = Some((score, offset, bytes_len));
        }
    }
    best.map(|(_, offset, len)| &ico[offset..offset + len])
}

unsafe fn load_embedded_tray_icon() -> Option<HICON> {
    let cx = GetSystemMetrics(SM_CXSMICON).max(16);
    let cy = GetSystemMetrics(SM_CYSMICON).max(16);
    let frame = select_ico_frame(JARVIS_ICO, cx.max(cy))?;
    let icon = CreateIconFromResourceEx(
        frame.as_ptr(),
        frame.len() as u32,
        1,
        0x0003_0000,
        cx,
        cy,
        LR_DEFAULTCOLOR,
    );
    (!icon.is_null()).then_some(icon)
}

unsafe fn icon_data(window: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = zeroed();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data.uFlags = NIF_MESSAGE | NIF_TIP | if icon.is_null() { 0 } else { NIF_ICON };
    data.uCallbackMessage = TRAY_MESSAGE;
    data.hIcon = icon;
    let title = wide("Jarvis · 单击打开 / 右键退出");
    let copy_len = title.len().min(data.szTip.len());
    data.szTip[..copy_len].copy_from_slice(&title[..copy_len]);
    data
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let context = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const TrayContext).as_ref();
    let action = match message {
        TRAY_MESSAGE => match lparam as u32 {
            WM_RBUTTONUP | WM_CONTEXTMENU => popup(window),
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(TrayAction::OpenPanel),
            _ => None,
        },
        WM_CLOSE => Some(TrayAction::Quit),
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        message
            if context
                .is_some_and(|context| message != 0 && message == context.taskbar_created) =>
        {
            if let Some(ctx) = context {
                Shell_NotifyIconW(NIM_ADD, &icon_data(window, ctx.icon));
            }
            return 0;
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    };
    if let (Some(context), Some(action)) = (context, action) {
        let _ = context.actions.send(action);
    }
    0
}

unsafe fn popup(window: HWND) -> Option<TrayAction> {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return None;
    }
    AppendMenuW(menu, MF_STRING, OPEN, wide("打开 Jarvis 驾驶舱").as_ptr());
    AppendMenuW(menu, MF_STRING, SCAN, wide("立即深度扫描").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, QUIT, wide("退出 Jarvis").as_ptr());
    let mut position: POINT = zeroed();
    GetCursorPos(&mut position);
    SetForegroundWindow(window);
    let picked = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        position.x,
        position.y,
        0,
        window,
        null(),
    );
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(menu);
    match picked as usize {
        OPEN => Some(TrayAction::OpenPanel),
        SCAN => Some(TrayAction::ScanCleaner),
        QUIT => Some(TrayAction::Quit),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn tray_loop_does_not_abort_when_immediately_stopped() {
        let (tx, _rx) = mpsc::channel();
        let res = run(tx, || true);
        assert!(res.is_ok(), "tray loop should stay resilient and exit cleanly when stopped: {res:?}");
    }

    #[test]
    fn embedded_ico_loads_real_hicon() {
        assert!(select_ico_frame(JARVIS_ICO, 32).is_some());
        let icon = unsafe { load_embedded_tray_icon() };
        assert!(icon.is_some(), "embedded jarvis.ico must produce a valid Win32 HICON");
        unsafe {
            DestroyIcon(icon.unwrap());
        }
    }
}
