use std::collections::HashSet;

use anyhow::{Result, ensure};
use windows::Win32::{
    Foundation::{LPARAM, RECT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK_EX, MapVirtualKeyW},
        WindowsAndMessaging::*,
    },
};

use crate::{
    Target,
    window::{alive, hwnd},
};

/// Types into the LDPlayer window by posting messages, so the window needs no focus and
/// LDPlayer's own keymapping still applies. Dropping it releases every key held.
pub struct InputTarget {
    t: Target,
    keys: HashSet<u16>,
}

impl InputTarget {
    pub fn new(t: Target) -> Result<Self> {
        ensure!(alive(t), "window is closed");
        Ok(Self {
            t,
            keys: HashSet::new(),
        })
    }

    fn post(&self, msg: u32, w: usize, l: LPARAM) -> Result<()> {
        unsafe { PostMessageW(Some(hwnd(self.t.render_hwnd)), msg, WPARAM(w), l)? };
        Ok(())
    }

    /// Whether the picture is wider than high. It turns with the app when Android rotates.
    pub fn is_wide(&self) -> bool {
        let mut r = RECT::default();
        let known = unsafe { GetClientRect(hwnd(self.t.render_hwnd), &mut r) }.is_ok();
        known && r.right >= r.bottom
    }

    pub fn key(&mut self, down: bool, scancode: u16) -> Result<()> {
        let ext = scancode >> 8 == 0xE0;
        let vk = unsafe { MapVirtualKeyW(scancode as u32, MAPVK_VSC_TO_VK_EX) };
        ensure!(vk != 0, "unknown scancode");
        let base = 1 | ((scancode as u32 & 0xff) << 16) | ((ext as u32) << 24);
        if down {
            let repeat = !self.keys.insert(scancode);
            self.post(
                WM_KEYDOWN,
                vk as usize,
                LPARAM((base | ((repeat as u32) << 30)) as isize),
            )
        } else if self.keys.remove(&scancode) {
            self.post(WM_KEYUP, vk as usize, LPARAM((base | 3 << 30) as isize))
        } else {
            Ok(())
        }
    }

    pub fn text(&mut self, text: &str) -> Result<()> {
        for u in text.encode_utf16() {
            self.post(WM_CHAR, u as usize, LPARAM(1))?;
        }
        Ok(())
    }

    pub fn release_all(&mut self) {
        for k in self.keys.clone() {
            let _ = self.key(false, k);
        }
    }
}

impl Drop for InputTarget {
    fn drop(&mut self) {
        self.release_all();
    }
}
