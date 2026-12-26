//! Runs the agent in the background: an icon near the clock, and a window with the web app in it.
#![windows_subsystem = "windows"]
mod host;
mod web;

use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
};

use anyhow::{Context, Result, ensure};
use ldr_agent::config::Config;
use windows::{
    Win32::{
        Foundation::{
            COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT,
            WPARAM,
        },
        Graphics::Gdi::{
            CreateFontIndirectW, CreateSolidBrush, HBRUSH, HDC, SetBkMode, TRANSPARENT,
        },
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO},
        Graphics::Gdi::{MonitorFromWindow, SetTextColor},
        System::{
            LibraryLoader::GetModuleHandleW,
            Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
            Threading::CreateMutexW,
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, GetDpiForSystem, SetProcessDpiAwarenessContext,
            },
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use host::{Host, State};
use wry::WebView;

/// A debug build is another program, so it can run next to the real one.
const CLASS: PCWSTR = if cfg!(debug_assertions) {
    w!("MyLDRemoteHostDebug")
} else {
    w!("MyLDRemoteHost")
};
const TITLE: PCWSTR = w!("MyLDRemote Host");
const WM_TRAY: u32 = WM_APP;
const WM_SHOW: u32 = WM_APP + 1;
/// From the web view: the page wants (1) or leaves (0) full screen.
const WM_FULLSCREEN: u32 = WM_APP + 2;
/// From the settings page: one of the ID_* below, or 0 when it only asks how things are.
const WM_PAGE: u32 = WM_APP + 3;
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("MyLDRemote");
const HIDDEN: &str = "--hidden";
const CREATE_NEW_CONSOLE: u32 = 0x10;

const ID_STATUS: i32 = 1;
const ID_DETAIL: i32 = 2;
const ID_TOGGLE: i32 = 10;
const ID_WEB: i32 = 11;
const ID_ADMIN: i32 = 12;
const ID_LOGS: i32 = 13;
const ID_AUTOSTART: i32 = 14;
const ID_SHOW: i32 = 20;
const ID_EXIT: i32 = 21;

/// The background of the web page, as blue, green and red, so that it does not flash when it opens.
const BACKGROUND: COLORREF = COLORREF(0xf2_ede8);
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);

struct Ui {
    host: Host,
    web_url: String,
    /// The page shown inside the window.
    page: String,
    web_data: PathBuf,
    agent: PathBuf,
    config: PathBuf,
    logs: PathBuf,
    shown: Option<State>,
    /// Why the page cannot be shown here.
    web_error: Option<String>,
    /// Where the window was before it went full screen.
    windowed: Option<WINDOWPLACEMENT>,
    on_icon: HICON,
    off_icon: HICON,
    background: HBRUSH,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static WEB: RefCell<Option<WebView>> = const { RefCell::new(None) };
    /// Opening the web view handles messages, which must not open a second one.
    static OPENING: Cell<bool> = const { Cell::new(false) };
    /// Explorer sends this after a restart, when its icons are gone.
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// Never show a dialog or menu inside `f`: their messages come back here.
fn with_ui<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|ui| ui.try_borrow_mut().ok()?.as_mut().map(f))
}

/// The same for the web view: moving or focusing it can send messages here.
fn with_web<T>(f: impl FnOnce(&WebView) -> T) -> Option<T> {
    WEB.with(|web| web.try_borrow().ok()?.as_ref().map(f))
}

fn main() {
    if let Err(e) = run() {
        // SAFETY: the strings outlive the call.
        unsafe { MessageBoxW(None, &HSTRING::from(format!("{e:#}")), TITLE, MB_ICONERROR) };
    }
}

fn run() -> Result<()> {
    // SAFETY: plain Win32 calls on this thread with strings that outlive them. The mutex is kept
    // until the process ends.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
        let _mutex = CreateMutexW(None, false, CLASS)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(CLASS, None) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                PostMessageW(Some(other), WM_SHOW, WPARAM(0), LPARAM(0))?;
            }
            return Ok(());
        }
    }

    let exe = std::env::current_exe()?;
    let agent = exe.with_file_name("ldr-agent.exe");
    ensure!(agent.is_file(), "Không tìm thấy {}", agent.display());
    let config = host::find_config(&exe)
        .context("Không tìm thấy config.toml. Hãy chép config.example.toml thành config.toml.")?;
    let cfg = Config::load(&config)?;
    let mut host = Host::new(&agent, &config, &cfg.data_dir, cfg.bind);
    host.start();
    let ui = Ui {
        host,
        page: web::page_url(&cfg),
        web_data: cfg.data_dir.join("webview"),
        web_url: cfg.allowed_origins.first().cloned().unwrap_or_default(),
        agent,
        config,
        logs: cfg.data_dir.join("logs"),
        shown: None,
        web_error: None,
        windowed: None,
        on_icon: icon([0x5a, 0xb0, 0x2e])?,
        off_icon: icon([0x80, 0x80, 0x80])?,
        // SAFETY: no pointers. It is used until the process ends.
        background: unsafe { CreateSolidBrush(BACKGROUND) },
    };
    UI.with(|slot| *slot.borrow_mut() = Some(ui));

    let window = create_window()?;
    tray(window, NIM_ADD);
    refresh(window);
    if !std::env::args().any(|a| a == HIDDEN) {
        show(window);
    }
    // SAFETY: a standard message loop on the thread that owns the window.
    unsafe {
        SetTimer(Some(window), 1, 500, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}

/// A filled circle in the given blue, green and red.
fn icon(color: [u8; 3]) -> Result<HICON> {
    const SIZE: i32 = 32;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for i in 0..SIZE * SIZE {
        // Twice the distance to the centre, to stay in whole numbers.
        let (x, y) = (2 * (i % SIZE) - SIZE + 1, 2 * (i / SIZE) - SIZE + 1);
        let inside = x * x + y * y <= 28 * 28;
        pixels.extend(if inside {
            [color[0], color[1], color[2], 255]
        } else {
            [0; 4]
        });
    }
    let mask = [0u8; (SIZE * SIZE / 8) as usize];
    // SAFETY: both buffers have the size that the dimensions call for.
    Ok(unsafe { CreateIcon(None, SIZE, SIZE, 1, 32, mask.as_ptr(), pixels.as_ptr()) }?)
}

fn px(v: i32) -> i32 {
    // SAFETY: no arguments.
    v * unsafe { GetDpiForSystem() } as i32 / 96
}

fn create_window() -> Result<HWND> {
    // SAFETY: Win32 calls on this thread; the class procedure has the required signature and every
    // string outlives its call.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: with_ui(|ui| ui.background).unwrap_or_default(),
            lpszClassName: CLASS,
            hIcon: with_ui(|ui| ui.on_icon).unwrap_or_default(),
            ..Default::default()
        };
        ensure!(RegisterClassW(&class) != 0, "RegisterClass");
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));

        let mut desk = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut desk).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let (width, height) = (
            px(1280).min(desk.right - desk.left),
            px(860).min(desk.bottom - desk.top),
        );
        let window = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            CLASS,
            TITLE,
            STYLE,
            desk.left + (desk.right - desk.left - width) / 2,
            desk.top + (desk.bottom - desk.top - height) / 2,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;

        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let font = CreateFontIndirectW(&metrics.lfMessageFont);
        metrics.lfMessageFont.lfHeight = metrics.lfMessageFont.lfHeight * 3 / 2;
        let large = CreateFontIndirectW(&metrics.lfMessageFont);

        let button = WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32);
        let text = WINDOW_STYLE(1); // SS_CENTER
        for (id, class, label, style) in [
            (ID_STATUS, w!("STATIC"), w!(""), text),
            (ID_DETAIL, w!("STATIC"), w!(""), text),
            (ID_TOGGLE, w!("BUTTON"), w!("Bật host"), button),
            (ID_WEB, w!("BUTTON"), w!("Mở bằng trình duyệt"), button),
        ] {
            let control = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                label,
                WS_CHILD | style,
                0,
                0,
                0,
                0,
                Some(window),
                Some(HMENU(id as usize as *mut _)),
                Some(instance),
                None,
            )?;
            let font = if id == ID_STATUS { large } else { font };
            SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        Ok(window)
    }
}

extern "system" fn on_message(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => refresh(window),
        WM_COMMAND => command(window, (wp.0 & 0xffff) as i32),
        WM_SHOW => show(window),
        WM_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => show(window),
            WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
            _ => {}
        },
        // Closing only hides the window; "Thoát" in the icon's menu ends the program.
        WM_CLOSE => {
            // SAFETY: the live window that gets this message.
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
            close_web(window);
        }
        WM_SIZE => arrange(window),
        // Keys go to the page without a click on it first.
        WM_ACTIVATE if wp.0 as u32 & 0xffff != WA_INACTIVE => {
            with_web(WebView::focus);
        }
        WM_FULLSCREEN => fullscreen(window, wp.0 != 0),
        WM_PAGE => {
            command(window, wp.0 as i32);
            with_web(|web| web::tell(web, autostart()));
        }
        WM_GETMINMAXINFO => {
            // SAFETY: Windows passes a MINMAXINFO with this message.
            let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize = POINT {
                x: px(710),
                y: px(400),
            };
        }
        WM_ENDSESSION if wp.0 != 0 => {
            with_ui(|ui| ui.host.stop_and_wait());
        }
        WM_DESTROY => {
            close_web(window);
            tray(window, NIM_DELETE);
            with_ui(|ui| ui.host.stop_and_wait());
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
        }
        // SAFETY: the device context belongs to the label that is about to be drawn.
        WM_CTLCOLORSTATIC => unsafe {
            let dc = HDC(wp.0 as *mut _);
            let failed = with_ui(|ui| matches!(ui.host.state(), State::Failed(_)));
            SetTextColor(
                dc,
                COLORREF(if failed == Some(true) {
                    0x1c_1cb0
                } else {
                    0x20_2020
                }),
            );
            SetBkMode(dc, TRANSPARENT);
            return LRESULT(with_ui(|ui| ui.background).unwrap_or_default().0 as isize);
        },
        _ if message == TASKBAR_CREATED.get() && message != 0 => tray(window, NIM_ADD),
        // SAFETY: passes the message on unchanged.
        _ => return unsafe { DefWindowProcW(window, message, wp, lp) },
    }
    LRESULT(0)
}

/// What the settings page may ask for. It is only there while the host runs, so "stop" is the toggle.
fn page_command(name: &str) -> Option<i32> {
    Some(match name {
        "state" => 0,
        "autostart" => ID_AUTOSTART,
        "logs" => ID_LOGS,
        "admin" => ID_ADMIN,
        "browser" => ID_WEB,
        "stop" => ID_TOGGLE,
        _ => return None,
    })
}

fn command(window: HWND, id: i32) {
    match id {
        ID_TOGGLE => {
            with_ui(|ui| {
                if ui.host.is_wanted() {
                    ui.host.stop()
                } else {
                    ui.host.start()
                }
            });
            refresh(window);
        }
        ID_WEB => {
            if let Some(url) = with_ui(|ui| ui.web_url.clone()) {
                open(window, &url);
            }
        }
        ID_LOGS => {
            if let Some(logs) = with_ui(|ui| ui.logs.clone()) {
                let _ = std::fs::create_dir_all(&logs);
                open(window, &logs.to_string_lossy());
            }
        }
        ID_ADMIN => {
            // A console, since the agent already asks for the password there. /k keeps it open to
            // read the authenticator link.
            let started = with_ui(|ui| {
                Command::new("cmd")
                    .raw_arg(format!(
                        "/k \"\"{}\" create-admin admin --config \"{}\"\"",
                        ui.agent.display(),
                        ui.config.display()
                    ))
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
            });
            if let Some(Err(e)) = started {
                complain(window, &e.to_string());
            }
        }
        ID_AUTOSTART => {
            if let Err(e) = set_autostart(!autostart()) {
                complain(window, &format!("{e:#}"));
            }
        }
        ID_SHOW => show(window),
        // SAFETY: called on the thread that owns the window.
        ID_EXIT => unsafe {
            let _ = DestroyWindow(window);
        },
        _ => {}
    }
}

/// Brings the window and the icon in line with the agent.
fn refresh(window: HWND) {
    let changed = with_ui(|ui| {
        ui.host.poll();
        let state = ui.host.state().clone();
        if ui.shown.as_ref() == Some(&state) {
            return None;
        }
        ui.shown = Some(state.clone());
        Some(state)
    });
    if let Some(Some(state)) = changed {
        set_text(window, ID_STATUS, label(&state));
        tray(window, NIM_MODIFY);
        detail(window);
        arrange(window);
    }
    open_web(window);
}

/// The text in place of the page.
fn detail(window: HWND) {
    let text = with_ui(|ui| match (ui.host.state(), &ui.web_error) {
        (State::Failed(reason), _) => reason.clone(),
        (State::Running, Some(e)) => format!(
            "Không hiện được trang web ở đây: {e}\nHãy cài Microsoft Edge WebView2 Runtime, hoặc bấm \
             \"Mở bằng trình duyệt\"."
        ),
        (State::Running, None) => "Đang mở trang web…".into(),
        _ => String::new(),
    });
    set_text(window, ID_DETAIL, &text.unwrap_or_default());
}

fn set_text(window: HWND, id: i32, text: &str) {
    // SAFETY: the controls live as long as the window and the string outlives the call.
    unsafe {
        if let Ok(control) = GetDlgItem(Some(window), id) {
            let _ = SetWindowTextW(control, &HSTRING::from(text));
        }
    }
}

fn web_area(window: HWND) -> RECT {
    let mut area = RECT::default();
    // SAFETY: a live window and a place for the answer.
    let _ = unsafe { GetClientRect(window, &mut area) };
    area
}

/// The page fills the window while the host runs. A page that is hidden goes on when the host is
/// back. Without it there is only what the page cannot offer then.
fn arrange(window: HWND) {
    let Some((running, off, broken, wanted)) = with_ui(|ui| {
        let state = ui.host.state();
        let off = matches!(state, State::Stopped | State::Failed(_));
        (
            *state == State::Running,
            off,
            ui.web_error.is_some(),
            ui.host.is_wanted(),
        )
    }) else {
        return;
    };
    // SAFETY: only asks about a live window.
    let minimized = unsafe { IsIconic(window) }.as_bool();
    let area = web_area(window);
    let page = with_web(|web| {
        // A hidden page stops asking the host for pictures.
        let _ = web.set_visible(running && !minimized);
        if !minimized {
            let _ = web.set_bounds(web::bounds(area));
        }
    });
    // After a failure the host tries again by itself, and the button ends that.
    let toggle = if wanted {
        w!("Ngừng thử lại")
    } else {
        w!("Bật host")
    };
    // SAFETY: the text is static and the control belongs to the window.
    unsafe {
        let _ = SetDlgItemTextW(window, ID_TOGGLE, toggle);
    }
    let empty = !(running && page.is_some());
    let top = (area.bottom - px(200)).max(0) / 2;
    for (id, shown, y, w, h) in [
        (ID_STATUS, empty, 0, 480, 32),
        (ID_DETAIL, empty, 100, 520, 90),
        (ID_TOGGLE, empty && off, 48, 160, 36),
        (ID_WEB, empty && running && broken, 48, 200, 36),
    ] {
        // SAFETY: the controls live as long as the window.
        unsafe {
            if let Ok(control) = GetDlgItem(Some(window), id) {
                let x = (area.right - px(w)) / 2;
                let _ = MoveWindow(control, x, top + px(y), px(w), px(h), true);
                let _ = ShowWindow(control, if shown { SW_SHOW } else { SW_HIDE });
            }
        }
    }
}

/// Shows the page once the host answers. Nothing is loaded while the window is closed.
fn open_web(window: HWND) {
    // SAFETY: only asks about a live window.
    let shown = || unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() };
    let wanted = with_ui(|ui| {
        let ready = *ui.host.state() == State::Running && ui.web_error.is_none();
        ready.then(|| (ui.page.clone(), ui.web_data.clone()))
    });
    let Some(Some((page, data))) = wanted else {
        return;
    };
    if OPENING.get() || !shown() || WEB.with(|web| web.borrow().is_some()) {
        return;
    }
    OPENING.set(true);
    let target = window.0 as usize;
    let post = move |message, value| {
        // SAFETY: a stale window handle only makes the call fail.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(target as *mut _)),
                message,
                WPARAM(value),
                LPARAM(0),
            )
        };
    };
    let opened = web::open(
        window,
        &page,
        &data,
        web_area(window),
        move |full| post(WM_FULLSCREEN, full.into()),
        move |name| {
            if let Some(id) = page_command(name) {
                post(WM_PAGE, id as usize);
            }
        },
    );
    OPENING.set(false);
    match opened {
        Ok(web) if shown() => {
            WEB.set(Some(web));
            arrange(window);
            with_web(WebView::focus);
        }
        Ok(_) => {} // closed meanwhile
        Err(e) => {
            with_ui(|ui| ui.web_error = Some(format!("{e:#}")));
            detail(window);
            arrange(window);
        }
    }
}

fn close_web(window: HWND) {
    // Taken out first: dropping it sends messages here.
    let web = WEB.take();
    drop(web);
    fullscreen(window, false);
}

fn fullscreen(window: HWND, on: bool) {
    // SAFETY: calls about a live window, with structures of the stated size that outlive them.
    unsafe {
        if on {
            let mut place = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let on_monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            if with_ui(|ui| ui.windowed.is_some()) != Some(false)
                || GetWindowPlacement(window, &mut place).is_err()
                || !GetMonitorInfoW(on_monitor, &mut monitor).as_bool()
            {
                return;
            }
            with_ui(|ui| ui.windowed = Some(place));
            let to = monitor.rcMonitor;
            let style = STYLE.0 & !WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0;
            SetWindowLongPtrW(window, GWL_STYLE, style as isize);
            let _ = SetWindowPos(
                window,
                Some(HWND_TOP),
                to.left,
                to.top,
                to.right - to.left,
                to.bottom - to.top,
                SWP_FRAMECHANGED,
            );
        } else if let Some(place) = with_ui(|ui| ui.windowed.take()).flatten() {
            let visible = if IsWindowVisible(window).as_bool() {
                WS_VISIBLE.0
            } else {
                0
            };
            SetWindowLongPtrW(window, GWL_STYLE, (STYLE.0 | visible) as isize);
            if visible != 0 {
                let _ = SetWindowPlacement(window, &place);
            } else {
                let hidden = WINDOWPLACEMENT {
                    showCmd: SW_HIDE.0 as u32,
                    ..place
                };
                let _ = SetWindowPlacement(window, &hidden);
            }
            let same = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(window, None, 0, 0, 0, 0, SWP_FRAMECHANGED | same);
        }
    }
    arrange(window);
}

fn label(state: &State) -> &'static str {
    match state {
        State::Stopped => "Host đang tắt",
        State::Starting => "Host đang khởi động…",
        State::Running => "Host đang chạy",
        State::Stopping => "Host đang dừng…",
        State::Failed(_) => "Host không chạy được",
    }
}

fn tray(window: HWND, action: NOTIFY_ICON_MESSAGE) {
    let Some((icon, text)) = with_ui(|ui| {
        let running = *ui.host.state() == State::Running;
        (
            if running { ui.on_icon } else { ui.off_icon },
            label(ui.host.state()),
        )
    }) else {
        return;
    };
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let last = data.szTip.len() - 1;
    for (to, from) in data.szTip[..last]
        .iter_mut()
        .zip(format!("MyLDRemote: {text}").encode_utf16())
    {
        *to = from;
    }
    // SAFETY: `data` is filled in and outlives the call; the icon lives until the process ends.
    unsafe {
        let _ = Shell_NotifyIconW(action, &data);
        for size in [ICON_SMALL, ICON_BIG] {
            let (size, icon) = (WPARAM(size as usize), LPARAM(icon.0 as isize));
            SendMessageW(window, WM_SETICON, Some(size), Some(icon));
        }
    }
}

fn menu(window: HWND) {
    let on = with_ui(|ui| ui.host.is_wanted()).unwrap_or(false);
    // SAFETY: the menu is made, shown and destroyed here, on the window's thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (id, text) in [
            (ID_SHOW, w!("Mở cửa sổ")),
            (ID_WEB, w!("Mở bằng trình duyệt")),
            (
                ID_TOGGLE,
                if on {
                    w!("Tắt host")
                } else {
                    w!("Bật host")
                },
            ),
            (ID_ADMIN, w!("Tạo quản trị viên…")),
            (ID_LOGS, w!("Mở thư mục log")),
            (ID_AUTOSTART, w!("Tự chạy khi đăng nhập Windows")),
            (ID_EXIT, w!("Thoát")),
        ] {
            let ticked = id == ID_AUTOSTART && autostart();
            let flags = MF_STRING | if ticked { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(menu, flags, id as usize, text);
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
    }
}

fn show(window: HWND) {
    // SAFETY: called on the thread that owns the window.
    unsafe {
        // Not SW_SHOWNORMAL, which would make a maximized or full screen window small.
        let how = if IsIconic(window).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(window, how);
        let _ = SetForegroundWindow(window);
    }
    with_ui(|ui| ui.web_error = None); // opening the window tries again
    detail(window);
    arrange(window);
    open_web(window);
}

fn open(window: HWND, target: &str) {
    // SAFETY: the string outlives the call.
    let result = unsafe {
        ShellExecuteW(
            Some(window),
            w!("open"),
            &HSTRING::from(target),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize <= 32 {
        complain(window, &format!("Không mở được {target}"));
    }
}

fn complain(window: HWND, text: &str) {
    // SAFETY: the string outlives the call.
    unsafe { MessageBoxW(Some(window), &HSTRING::from(text), TITLE, MB_ICONWARNING) };
}

fn autostart() -> bool {
    // SAFETY: only asks whether the value exists.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
        .is_ok()
    }
}

fn set_autostart(on: bool) -> Result<()> {
    if !on {
        // SAFETY: constant strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME).ok()? };
        return Ok(());
    }
    let command = format!("\"{}\" {HIDDEN}", std::env::current_exe()?.display());
    let value: Vec<u16> = command.encode_utf16().chain([0]).collect();
    // SAFETY: the length is that of the buffer, in bytes.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
        .ok()?;
    }
    Ok(())
}
