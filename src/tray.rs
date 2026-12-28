//! RustFlix has one root window, shared by the library and the native player.
//! The window owns the icon only from a successful hide until the next open.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, ptr};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 0x4c5;
const ID: usize = CALLBACK as usize;
const ICON: u32 = 1;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Event {
    Open,
    Quit,
    Unavailable,
}

// The subclass and eframe run on the same thread. Do not retain a pointer
// to Rust objects across the nested message loop of the native menu.
thread_local! {
    static PENDING: Cell<Option<Event>> = const { Cell::new(None) };
}

pub(super) struct Tray(HWND);

impl Tray {
    pub(super) fn attach(frame: &eframe::Frame) -> Option<Self> {
        let RawWindowHandle::Win32(win) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        let hwnd = win.hwnd.get() as HWND;
        // SAFETY: this is RustFlix's live eframe window on its owning thread.
        unsafe {
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            if created == 0 || SetWindowSubclass(hwnd, Some(callback), ID, created as usize) == 0 {
                return None;
            }
            PENDING.set(None);
            let tray = Self(hwnd);
            // Hidden windows can miss normal winit redraws. Continue polling
            // the download queue, playback updates and RustPilot while hidden.
            if !add_icon(hwnd) || SetTimer(hwnd, ID, 500, None) == 0 {
                return None; // Drop rolls back the subclass and partial icon.
            }
            Some(tray)
        }
    }

    pub(super) fn poll(&self) -> Option<Event> {
        PENDING.take()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        detach(self.0);
    }
}

fn detach(hwnd: HWND) {
    // SAFETY: destruction can precede Drop, so detach only our own subclass once.
    unsafe {
        if RemoveWindowSubclass(hwnd, Some(callback), ID) != 0 {
            KillTimer(hwnd, ID);
            Shell_NotifyIconW(NIM_DELETE, &identity(hwnd));
        }
    }
}

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON,
        ..Default::default()
    }
}

fn add_icon(hwnd: HWND) -> bool {
    let mut icon = identity(hwnd);
    icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    icon.uCallbackMessage = CALLBACK;
    for (slot, unit) in icon.szTip.iter_mut().zip("RustFlix".encode_utf16()) {
        *slot = unit;
    }
    // SAFETY: build.rs embeds icon 1. Windows owns the shared image.
    unsafe {
        icon.hIcon = LoadImageW(
            GetModuleHandleW(ptr::null()),
            ptr::without_provenance(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        );
        if icon.hIcon.is_null()
            || (Shell_NotifyIconW(NIM_ADD, &icon) == 0 && Shell_NotifyIconW(NIM_MODIFY, &icon) == 0)
        {
            return false;
        }
        icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &icon) != 0
    }
}

fn menu(hwnd: HWND, mut pos: POINT) -> Option<Event> {
    // SAFETY: invoked from the user's menu request for RustFlix's own icon.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Some(Event::Open);
        }
        let ready = AppendMenuW(menu, MF_STRING, 1, w!("Ouvrir RustFlix")) != 0
            && AppendMenuW(menu, MF_STRING, 2, w!("Quitter RustFlix")) != 0;
        if !ready {
            DestroyMenu(menu);
            return Some(Event::Open);
        }
        if pos.x == -1 && pos.y == -1 {
            GetCursorPos(&mut pos);
        }
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pos.x,
            pos.y,
            0,
            hwnd,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match choice {
            1 => Some(Event::Open),
            2 => Some(Event::Quit),
            _ => {
                Shell_NotifyIconW(NIM_SETFOCUS, &identity(hwnd));
                None
            }
        }
    }
}

enum Notification {
    Open,
    Menu(POINT),
}

fn notification(wparam: WPARAM, lparam: LPARAM) -> Option<Notification> {
    if (lparam as u32 >> 16) != ICON {
        return None;
    }
    match (lparam as u32) & 0xffff {
        NIN_SELECT | KEY_SELECT | WM_LBUTTONUP => Some(Notification::Open),
        WM_CONTEXTMENU => Some(Notification::Menu(POINT {
            x: wparam as i16 as i32,
            y: (wparam >> 16) as i16 as i32,
        })),
        _ => None,
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    taskbar_created: usize,
) -> LRESULT {
    if msg == WM_TIMER && wparam == ID {
        unsafe { PostMessageW(hwnd, WM_PAINT, 0, 0) };
        return 0;
    }
    let event = if msg == CALLBACK {
        match notification(wparam, lparam) {
            Some(Notification::Open) => Some(Event::Open),
            Some(Notification::Menu(pos)) => menu(hwnd, pos),
            None => None,
        }
    } else if msg == taskbar_created as u32 {
        (!add_icon(hwnd)).then_some(Event::Unavailable)
    } else {
        if msg == WM_NCDESTROY {
            detach(hwnd);
        }
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    };
    if let Some(event) = event
        && PENDING.get() != Some(Event::Quit)
    {
        PENDING.set(Some(event));
        unsafe { PostMessageW(hwnd, WM_PAINT, 0, 0) };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_and_context_menu_are_scoped_to_our_icon() {
        let message = |event| ((ICON << 16) | event) as LPARAM;
        for action in [NIN_SELECT, KEY_SELECT, WM_LBUTTONUP] {
            assert!(matches!(
                notification(0, message(action)),
                Some(Notification::Open)
            ));
        }
        assert!(notification(0, NIN_SELECT as LPARAM).is_none());
        assert!(notification(0, message(WM_MOUSEMOVE)).is_none());
        let point = (125 << 16) | (-318_i16) as u16 as usize;
        let Some(Notification::Menu(pos)) = notification(point, message(WM_CONTEXTMENU)) else {
            panic!("menu demandé");
        };
        assert_eq!((pos.x, pos.y), (-318, 125));
    }
}
