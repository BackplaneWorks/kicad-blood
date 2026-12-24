//! Reparent the hidden SDL window before the first render. Placement is posted
//! asynchronously so a GPU upload in the other process cannot stall a resize.
use super::{Bounds, Pixels, Result, Window, physical_rect};
use anyhow::{Context, ensure};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::*,
};

struct Search {
    pid: u32,
    found: HWND,
}

fn owner_pid(hwnd: HWND) -> u32 {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut id);
    }
    id
}

unsafe extern "system" fn locate(hwnd: HWND, param: LPARAM) -> i32 {
    // EnumWindows is synchronous. The sole caller owns this Search for its duration.
    let search = unsafe { &mut *(param as *mut Search) };
    if owner_pid(hwnd) != search.pid {
        return 1;
    }
    let mut title = [0u16; 64];
    let n = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    if n > 0
        && String::from_utf16_lossy(&title[..n as usize]).starts_with("SexyRendr")
        && unsafe { GetWindow(hwnd, GW_OWNER) }.is_null()
    {
        search.found = hwnd;
        return 0;
    }
    1
}

pub(super) struct Dock {
    child: HWND,
    parent: HWND,
    pid: u32,
    last: Option<[i32; 4]>,
    scale: f32,
}
impl Dock {
    pub(super) fn adopt(pid: u32, window: &Window) -> Result<Self> {
        let raw = HasWindowHandle::window_handle(window).map_err(|e| anyhow::anyhow!("{e}"))?;
        let RawWindowHandle::Win32(handle) = raw.as_raw() else {
            anyhow::bail!("Expected a Win32 editor window")
        };
        let parent = handle.hwnd.get() as HWND;
        let mut search = Search {
            pid,
            found: null_mut(),
        };
        // Only the renderer process we launched may supply the hosted window.
        unsafe {
            EnumWindows(Some(locate), &mut search as *mut Search as LPARAM);
        }
        let child = search.found;
        ensure!(
            !child.is_null() && owner_pid(child) == pid,
            "SexyRendr window unavailable"
        );
        // SDL starts the window hidden. SetParent does not update WS_POPUP/WS_CHILD.
        unsafe {
            let style = GetWindowLongW(child, GWL_STYLE) as u32;
            let strip = WS_POPUP
                | WS_CAPTION
                | WS_THICKFRAME
                | WS_SYSMENU
                | WS_MAXIMIZEBOX
                | WS_MINIMIZEBOX;
            SetWindowLongW(
                child,
                GWL_STYLE,
                ((style & !strip) | WS_CHILD | WS_CLIPSIBLINGS) as i32,
            );
            let ext = GetWindowLongW(child, GWL_EXSTYLE) as u32;
            SetWindowLongW(
                child,
                GWL_EXSTYLE,
                (ext & !(WS_EX_APPWINDOW | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE)) as i32,
            );
            SetParent(child, parent);
            ensure!(
                GetAncestor(child, GA_PARENT) == parent,
                "Could not dock the SexyRendr window"
            );
            let flags = GetWindowLongW(parent, GWL_STYLE) as u32;
            SetWindowLongW(parent, GWL_STYLE, (flags | WS_CLIPCHILDREN) as i32);
        }
        Ok(Self {
            pid,
            child,
            parent,
            last: None,
            scale: 0.,
        })
    }
    fn attached(&self) -> bool {
        owner_pid(self.child) == self.pid
            && unsafe { GetAncestor(self.child, GA_PARENT) } == self.parent
    }
    pub(super) fn hide(&self) {
        if self.attached() {
            unsafe {
                ShowWindowAsync(self.child, SW_HIDE);
            }
        }
    }
    pub(super) fn place(&mut self, b: Bounds<Pixels>, scale: f32, show: bool) -> Result<bool> {
        let rect = physical_rect(b, scale)?;
        if self.last != Some(rect) || show {
            ensure!(self.attached(), "SexyRendr window disconnected");
            let [x, y, w, h] = rect;
            let mut flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS;
            if show {
                flags |= SWP_FRAMECHANGED | SWP_SHOWWINDOW;
            }
            if unsafe { SetWindowPos(self.child, null_mut(), x, y, w, h, flags) } == 0 {
                return Err(std::io::Error::last_os_error()).context("Positioning SexyRendr");
            }
            self.last = Some(rect);
        }
        Ok(std::mem::replace(&mut self.scale, scale) != scale)
    }
}
