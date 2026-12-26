use std::{fs, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::*,
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

use crate::Target;

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

pub fn alive(t: Target) -> bool {
    unsafe {
        IsWindow(Some(hwnd(t.top_hwnd))).as_bool() && IsWindow(Some(hwnd(t.render_hwnd))).as_bool()
    }
}

pub fn minimized(t: Target) -> bool {
    unsafe { IsIconic(hwnd(t.top_hwnd)).as_bool() }
}

fn rect(h: isize) -> Result<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd(h), &mut r)? };
    Ok(r)
}

/// The render area inside the top-level window, in pixels.
pub fn crop(t: Target) -> Result<RECT> {
    let (top, ren) = (rect(t.top_hwnd)?, rect(t.render_hwnd)?);
    let r = RECT {
        left: ren.left - top.left,
        top: ren.top - top.top,
        right: ren.right - top.left,
        bottom: ren.bottom - top.top,
    };
    ensure!(
        r.left >= 0 && r.top >= 0 && r.right - r.left > 16 && r.bottom - r.top > 16,
        "render area is outside the window"
    );
    Ok(r)
}

fn note(top: isize) -> PathBuf {
    std::env::temp_dir().join(format!("ldr-window-{top}.txt"))
}

/// Enlarges the window while somebody watches; dropping it puts the old size and place back.
/// It goes under all other windows, so that it does not cover what the user of this PC works on
/// and catch their clicks. It stays there afterwards, until the user brings it up.
/// Those are also kept on disk, so [`restore_windows`] can undo it after a crash.
pub struct Enlarged {
    t: Target,
    old: RECT,
    /// What the window has around the render area: left, top, and the sums of both sides.
    frame: (i32, i32, i32, i32),
    width: i32,
    /// Where it was put. The user may move it while somebody watches.
    at: (i32, i32),
}

/// Off 16:9 by no more than the rounding of a small window. LDPlayer keeps 16:9 by leaving a border,
/// and the picture would then be stretched to fill it.
pub fn is_wide(w: u32, h: u32) -> bool {
    w.abs_diff(h * 16 / 9) <= 4 || h.abs_diff(w * 16 / 9) <= 4
}

/// The render area scaled so that its longer side is `width`; both sides even.
fn scaled(cw: i32, ch: i32, width: i32) -> (i32, i32) {
    let short = if is_wide(cw as u32, ch as u32) {
        width * 9 / 16
    } else {
        width * cw.min(ch) / cw.max(ch)
    };
    let (long, short) = ((width + 1) & !1, (short + 1) & !1);
    if cw >= ch {
        (long, short)
    } else {
        (short, long)
    }
}

/// Moves `from`, `len` long, into `low..high`; to the start when it is longer than that.
fn inside(from: i32, len: i32, low: i32, high: i32) -> i32 {
    from.min(high - len).max(low)
}

impl Enlarged {
    /// Returns None when the render area already has at least `width` pixels.
    pub fn new(t: Target, width: i32) -> Result<Option<Self>> {
        let (old, c) = (rect(t.top_hwnd)?, crop(t)?);
        let (cw, ch) = (c.right - c.left, c.bottom - c.top);
        if cw.max(ch) >= width {
            return Ok(None);
        }
        let (w, h) = (old.right - old.left, old.bottom - old.top);
        fs::write(
            note(t.top_hwnd),
            format!("{w} {h} {} {}", old.left, old.top),
        )
        .context("save the window size")?;
        let mut me = Self {
            t,
            old,
            frame: (c.left, c.top, w - cw, h - ch),
            width,
            at: (old.left, old.top),
        };
        me.place()?;
        Ok(Some(me))
    }

    /// Another size for the same window. Never by restoring it first: resizing takes a moment, and
    /// reading the window meanwhile would take the enlarged size for the user's own.
    /// False when the user's own size is already enough.
    pub fn set_width(&mut self, width: i32) -> Result<bool> {
        let (w, h) = (
            self.old.right - self.old.left,
            self.old.bottom - self.old.top,
        );
        if (w - self.frame.2).max(h - self.frame.3) >= width {
            return Ok(false);
        }
        if self.width != width {
            self.width = width;
            self.place()?;
        }
        Ok(true)
    }

    /// Keeps the render area on one monitor. LDPlayer does not draw what lies outside of all of
    /// them, and that part stays black in the picture. The title bar may end up outside.
    fn place(&mut self) -> Result<()> {
        let c = crop(self.t)?;
        let (w, h) = scaled(c.right - c.left, c.bottom - c.top, self.width);
        let (left, top, across, down) = self.frame;
        let mut m = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: plain query; `m` has its size set.
        let known = unsafe {
            GetMonitorInfoW(MonitorFromRect(&self.old, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
        };
        self.at = (self.old.left, self.old.top);
        if known {
            let on = m.rcMonitor;
            self.at = (
                inside(self.old.left + left, w, on.left, on.right) - left,
                inside(self.old.top + top, h, on.top, on.bottom) - top,
            );
        }
        let size = (w + across, h + down);
        put(self.t.top_hwnd, Some(self.at), size, Some(HWND_BOTTOM))
    }
}

impl Drop for Enlarged {
    fn drop(&mut self) {
        let old = self.old;
        // A window the user has moved meanwhile stays where they put it.
        let unmoved = rect(self.t.top_hwnd).is_ok_and(|r| (r.left, r.top) == self.at);
        let at = unmoved.then_some((old.left, old.top));
        let size = (old.right - old.left, old.bottom - old.top);
        if put(self.t.top_hwnd, at, size, None).is_ok() {
            let _ = fs::remove_file(note(self.t.top_hwnd));
        }
    }
}

/// Resizes the window, moves it when there is a place, and puts it behind `after` if given.
fn put(top: isize, at: Option<(i32, i32)>, (w, h): (i32, i32), after: Option<HWND>) -> Result<()> {
    let mut flags = SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    if after.is_none() {
        flags |= SWP_NOZORDER;
    }
    if at.is_none() {
        flags |= SWP_NOMOVE;
    }
    let (x, y) = at.unwrap_or_default();
    unsafe { SetWindowPos(hwnd(top), after, x, y, w, h, flags)? };
    Ok(())
}

/// Undoes enlargements left behind by an agent that was killed. Call once at startup.
pub fn restore_windows() {
    let Ok(dir) = fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for f in dir.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let Some(top) = name
            .strip_prefix("ldr-window-")
            .and_then(|n| n.strip_suffix(".txt"))
            .and_then(|n| n.parse::<isize>().ok())
        else {
            continue;
        };
        let saved: Vec<i32> = fs::read_to_string(f.path())
            .unwrap_or_default()
            .split(' ')
            .filter_map(|n| n.parse().ok())
            .collect();
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd(top), &mut class) } as usize;
        // Window handles are reused, so only touch it if it is still an LDPlayer window.
        if String::from_utf16_lossy(&class[..n]) == "LDPlayerMainFrame" {
            let _ = match saved[..] {
                [w, h, x, y] => put(top, Some((x, y)), (w, h), None),
                [w, h] => put(top, None, (w, h), None), // written by an older version
                _ => Ok(()),
            };
        }
        let _ = fs::remove_file(f.path());
    }
}

/// JPEG of the current picture, scaled to `width`. Blocking; call it from `spawn_blocking`.
pub fn thumbnail(t: Target, width: u32) -> Result<Vec<u8>> {
    ensure!(alive(t) && !minimized(t), "window is closed or minimized");
    // PrintWindow would wait for it for good, and the few threads for thumbnails with it.
    // SAFETY: only asks about a window.
    let hangs = unsafe { IsHungAppWindow(hwnd(t.top_hwnd)) }.as_bool();
    ensure!(!hangs, "window does not answer");
    let (win, c) = (rect(t.top_hwnd)?, crop(t)?);
    let (ww, wh) = (win.right - win.left, win.bottom - win.top);
    let (cw, ch) = (c.right - c.left, c.bottom - c.top);
    let (w, h) = (width as i32, (width as i32 * ch / cw).clamp(1, 4096));
    let mut px = vec![0u8; (w * h * 4) as usize];
    // SAFETY: every GDI object is released below on all paths; `px` is exactly w*h*4 bytes.
    unsafe {
        let screen = GetDC(None);
        let (full, small) = (
            CreateCompatibleDC(Some(screen)),
            CreateCompatibleDC(Some(screen)),
        );
        let (fb, sb) = (
            CreateCompatibleBitmap(screen, ww, wh),
            CreateCompatibleBitmap(screen, w, h),
        );
        let (of, os) = (
            SelectObject(full, fb.into()),
            SelectObject(small, sb.into()),
        );
        // 2 = PW_RENDERFULLCONTENT: includes what the GPU draws, without the WGC yellow border.
        let ok = PrintWindow(hwnd(t.top_hwnd), full, PRINT_WINDOW_FLAGS(2)).as_bool();
        SetStretchBltMode(small, HALFTONE);
        let ok = ok
            && StretchBlt(
                small,
                0,
                0,
                w,
                h,
                Some(full),
                c.left,
                c.top,
                cw,
                ch,
                SRCCOPY,
            )
            .as_bool();
        SelectObject(small, os);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let lines = GetDIBits(
            small,
            sb,
            0,
            h as u32,
            Some(px.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(full, of);
        let _ = (
            DeleteObject(fb.into()),
            DeleteObject(sb.into()),
            DeleteDC(full),
            DeleteDC(small),
        );
        ReleaseDC(None, screen);
        if !ok || lines != h {
            bail!("could not read the window picture");
        }
    }
    let mut jpg = Vec::with_capacity(16 * 1024);
    jpeg_encoder::Encoder::new(&mut jpg, 70).encode(
        &px,
        w as u16,
        h as u16,
        jpeg_encoder::ColorType::Bgra,
    )?;
    Ok(jpg)
}

/// Process id and windows of every open LDPlayer. Reads nothing of LDPlayer's own files.
pub fn player_windows() -> Vec<(u32, Target)> {
    let mut found = Vec::new();
    let mut top = None;
    // SAFETY: plain window queries; a window that closes meanwhile makes them return nothing.
    while let Ok(h) = unsafe { FindWindowExW(None, top, w!("LDPlayerMainFrame"), None) } {
        top = Some(h);
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if let Ok(render) = unsafe { FindWindowExW(Some(h), None, w!("RenderWindow"), None) } {
            found.push((
                pid,
                Target {
                    top_hwnd: h.0 as isize,
                    render_hwnd: render.0 as isize,
                },
            ));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlarging_keeps_exactly_16_to_9() {
        assert_eq!(scaled(638, 358, 1920), (1920, 1080));
        assert_eq!(scaled(638, 358, 1280), (1280, 720));
        assert_eq!(scaled(358, 638, 1280), (720, 1280));
        assert_eq!(scaled(1916, 1078, 1280), (1280, 720));
        assert_eq!(scaled(800, 600, 1280), (1280, 960));
    }

    #[test]
    fn the_picture_stays_on_its_monitor() {
        assert_eq!(inside(100, 1280, 0, 1920), 100);
        assert_eq!(inside(1281, 1280, 0, 1920), 640);
        assert_eq!(inside(-1919, 1920, -1920, 0), -1920);
        assert_eq!(inside(427, 1080, 0, 1080), 0);
        // Portrait at full HD is taller than the monitor.
        assert_eq!(inside(300, 1920, 0, 1080), 0);
    }
}
