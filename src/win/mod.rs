//! aegis in a window of its own (`aegis-app.exe`): the same screens as in a
//! terminal, with a title bar, a blurred background, an icon by the clock with
//! the watts, a key that shows and hides it, and a mini mode that stays on
//! top.
//!
//! Two threads. This one owns the window and never draws: while the user drags
//! or resizes, Windows keeps it busy. The app thread runs the usual event loop
//! (`app::run_in`), draws into `Surface` and asks for a repaint.

use crate::app::{self, Host, Now};
use crate::paths;
use crate::tariff::Tariff;
use crate::theme::palette;
use crate::ui::wave::Bands;
use crate::visibility::Seen;
use crate::window::config::{self, Config, Place};
use crate::window::status;
use crate::window::surface::{self, Button, Cells, Surface};
use ratatui::Terminal;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::cell::{Cell, OnceCell};
use std::io;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// From the icon by the clock.
const MSG_TRAY: u32 = WM_APP + 1;
/// From the app thread: the watts changed.
const MSG_STATUS: u32 = WM_APP + 2;
/// From a second `aegis-app.exe`: show yourself.
const MSG_SHOW: u32 = WM_APP + 3;
/// From the app thread: `q`, which was not text.
const MSG_HIDE: u32 = WM_APP + 4;
/// A window covered by others needs no animation; checked while unfocused.
const TIMER_SEEN: usize = 1;

const FULL_STYLE: u32 = WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
const MINI_STYLE: u32 = WS_POPUP;

/// What both threads touch.
struct Shared {
    surface: &'static Mutex<Surface>,
    /// Someone can see the window.
    seen: AtomicBool,
    mini: AtomicBool,
    /// The screen wants the pointer's moves (Home's eye).
    motion: AtomicBool,
    /// Counts drawn frames, so a resize can wait for its own.
    frames: AtomicU32,
    status: Mutex<Option<Now>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get().expect("set before the window exists")
}

fn surface() -> MutexGuard<'static, Surface> {
    shared().surface.lock().unwrap_or_else(|e| e.into_inner())
}

/// The window thread's own state. Plain cells: a Win32 call can re-enter
/// `wndproc` at any point, and a borrow held across one would panic.
struct Ui {
    events: OnceCell<Sender<Event>>,
    config: OnceCell<Config>,
    place: Cell<Place>,
    scale: Cell<f32>,
    /// The hotkey was free.
    has_hotkey: Cell<bool>,
    tray: Cell<HICON>,
    taskbar_created: Cell<u32>,
    pressed: Cell<Option<Button>>,
    /// The cell the pointer was last reported on.
    pointer_cell: Cell<Option<(u16, u16)>>,
    /// Wheel turned but not yet a whole step (a touchpad's small deltas).
    wheel: Cell<i32>,
}

thread_local! {
    static UI: Ui = const { Ui {
        events: OnceCell::new(),
        config: OnceCell::new(),
        place: Cell::new(Place { full: None, maximized: false, mini: None, in_mini: false, hinted: false }),
        scale: Cell::new(1.0),
        has_hotkey: Cell::new(false),
        tray: Cell::new(null_mut()),
        taskbar_created: Cell::new(0),
        pressed: Cell::new(None),
        pointer_cell: Cell::new(None),
        wheel: Cell::new(0),
    } };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn send(e: Event) {
    UI.with(|u| u.events.get().map(|s| s.send(e).is_ok()));
}

/// Runs until the user picks "Salir". `hidden`: start by the clock only.
pub fn run(hidden: bool) -> io::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = wide("aegis-app");
        let other = FindWindowW(class.as_ptr(), null());
        if !other.is_null() {
            if !hidden {
                let mut pid = 0;
                GetWindowThreadProcessId(other, &mut pid);
                AllowSetForegroundWindow(pid);
                PostMessageW(other, MSG_SHOW, 0, 0);
            }
            return Ok(());
        }

        let config = Config::load(&paths::config_dir().join("window"));
        std::fs::create_dir_all(paths::data_dir())?;
        let place = Place::load(&config::place_path(&paths::data_dir()));
        let _ = SHARED.set(Shared {
            surface: Box::leak(Box::new(Mutex::new(Surface::new(config.opacity)))),
            seen: AtomicBool::new(false),
            mini: AtomicBool::new(false),
            motion: AtomicBool::new(false),
            frames: AtomicU32::new(0),
            status: Mutex::new(None),
        });
        let (tx, rx) = channel();
        UI.with(|u| {
            u.place.set(place);
            let _ = u.events.set(tx);
            let _ = u.config.set(config.clone());
            let msg = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            u.taskbar_created.set(msg);
        });

        let module = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: module,
            // the program's own icon (build.rs)
            hIcon: LoadIconW(module, 1 as _),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("aegis").as_ptr(),
            FULL_STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        dress(hwnd);
        if let Some((mods, key, _)) = &config.hotkey {
            let ok = RegisterHotKey(hwnd, 1, mods | MOD_NOREPEAT, *key) != 0;
            UI.with(|u| u.has_hotkey.set(ok));
        }
        place_window(hwnd, place.in_mini);
        update_tray(hwnd, NIM_ADD);

        let window = hwnd as usize;
        std::thread::spawn(move || {
            let r = app_thread(window, rx);
            if let Err(e) = r {
                eprintln!("aegis-app: {e}");
            }
            // Without its screens the window is of no use.
            PostMessageW(window as HWND, WM_DESTROY, 0, 0);
        });
        if hidden {
            send(Event::FocusLost); // or it would animate by the clock
        } else {
            show(hwnd);
        }

        let mut msg = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

fn app_thread(window: usize, events: Receiver<Event>) -> io::Result<()> {
    let backend = Cells {
        surface: shared().surface,
        flush: move |s: &mut Surface| {
            if let Some((l, t, r, b)) = s.take_dirty() {
                let rect = RECT {
                    left: l as i32,
                    top: t as i32,
                    right: r as i32,
                    bottom: b as i32,
                };
                unsafe { InvalidateRect(window as HWND, &rect, 0) };
            }
            shared().frames.fetch_add(1, Relaxed);
        },
    };
    app::run_in(
        &mut Terminal::new(backend)?,
        &mut Window { window, events },
        paths::csv(),
        paths::data_dir(),
        Tariff::load(&paths::tariff()),
        Bands::load(&paths::panel()),
    )
}

/// The event loop's view of the window.
struct Window {
    window: usize,
    events: Receiver<Event>,
}

impl Host for Window {
    fn poll(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        match self.events.recv_timeout(timeout) {
            Ok(e) => Ok(Some(e)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(e) => Err(io::Error::other(e)),
        }
    }

    fn seen(&self) -> Seen {
        if shared().seen.load(Relaxed) {
            Seen::Visible
        } else {
            Seen::Hidden
        }
    }

    fn mini(&self) -> bool {
        shared().mini.load(Relaxed)
    }

    fn now(&mut self, now: Option<Now>) {
        let mut s = shared().status.lock().unwrap_or_else(|e| e.into_inner());
        if *s != now {
            *s = now;
            unsafe { PostMessageW(self.window as HWND, MSG_STATUS, 0, 0) };
        }
    }

    fn quit(&mut self) -> bool {
        // SAFETY: posting to our own window; it is ignored once it is gone.
        unsafe { PostMessageW(self.window as HWND, MSG_HIDE, 0, 0) };
        false
    }

    fn want_motion(&mut self, on: bool) {
        shared().motion.store(on, Relaxed);
    }

    fn wakes(&self) -> bool {
        true
    }
}

/// Dark, rounded, blurred, with a thin neon edge. A Windows that lacks one of
/// these ignores it.
unsafe fn dress(hwnd: HWND) {
    let set = |what: i32, value: i32| unsafe {
        DwmSetWindowAttribute(hwnd, what as u32, (&raw const value).cast(), 4) >= 0
    };
    let (r, g, b) = palette::channels(palette::EDGE);
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    set(DWMWA_BORDER_COLOR, i32::from_le_bytes([r, g, b, 0]));
    if !set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW) {
        surface().make_solid();
        return;
    }
    let all = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &all) };
}

fn is_mini() -> bool {
    shared().mini.load(Relaxed)
}

/// Gives the window the shape of a mode, where that mode was last left. It
/// must be hidden: Windows only drops its taskbar button then.
unsafe fn place_window(hwnd: HWND, mini: bool) {
    unsafe {
        let place = UI.with(|u| u.place.get());
        shared().mini.store(mini, Relaxed);
        let (style, ex) = if mini {
            // never takes the keyboard from a game
            (
                MINI_STYLE,
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            )
        } else {
            (FULL_STYLE, WS_EX_APPWINDOW)
        };
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);

        let saved = if mini {
            place.mini.map(|[x, y]| (x, y, 100, 60))
        } else {
            place.full.map(|[x, y, w, h]| (x, y, w, h))
        };
        // A monitor that is gone does not take the window with it.
        let saved = saved.filter(|&(x, y, w, h)| {
            let middle = POINT {
                x: x + w / 2,
                y: y + h / 2,
            };
            !MonitorFromPoint(middle, MONITOR_DEFAULTTONULL).is_null()
        });
        let anchor = saved.map_or(POINT { x: 0, y: 0 }, |(x, y, w, h)| POINT {
            x: x + w / 2,
            y: y + h / 2,
        });
        let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTOPRIMARY);
        let mut dpi = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
        let scale = dpi.0 as f32 / 96.0;
        UI.with(|u| u.scale.set(scale));
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        GetMonitorInfoW(monitor, &mut info);
        let work = info.rcWork;

        let (x, y, w, h) = if mini {
            let (w, h) = Surface::size_for(surface::MINI, scale, true);
            let gap = (16.0 * scale) as i32;
            let corner = (work.right - w - gap, work.top + gap);
            let (x, y) = saved.map_or(corner, |(x, y, ..)| (x, y));
            (x, y, w, h)
        } else {
            saved.unwrap_or_else(|| {
                let (w, h) = outer(hwnd, surface::DEFAULT, scale);
                let w = w.min(work.right - work.left);
                let h = h.min(work.bottom - work.top);
                let x = (work.left + work.right - w) / 2;
                (x, (work.top + work.bottom - h) / 2, w, h)
            })
        };
        let after = if mini { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let flags = SWP_FRAMECHANGED | SWP_NOACTIVATE;
        SetWindowPos(hwnd, after, x, y, w, h, flags);
        relayout(hwnd);
    }
}

/// The window's size for a grid: Windows adds invisible borders on the sides
/// and the bottom, to grab it by.
unsafe fn outer(_hwnd: HWND, grid: (usize, usize), scale: f32) -> (i32, i32) {
    let (w, h) = Surface::size_for(grid, scale, false);
    let border = frame(scale);
    (w + 2 * border, h + border)
}

fn frame(scale: f32) -> i32 {
    let dpi = (scale * 96.0) as u32;
    unsafe {
        GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Fits the surface to the window, and waits a moment for the app thread to
/// fill it, so a resize does not flash empty.
unsafe fn relayout(hwnd: HWND) {
    unsafe {
        let mut r = zeroed();
        GetClientRect(hwnd, &mut r);
        if r.right <= 0 || r.bottom <= 0 {
            return;
        }
        let scale = UI.with(|u| u.scale.get());
        let before = {
            let mut s = surface();
            s.maximized = IsZoomed(hwnd) != 0;
            s.layout(r.right as usize, r.bottom as usize, scale, is_mini());
            shared().frames.load(Relaxed)
        };
        send(Event::Resize(0, 0));
        let start = Instant::now();
        while IsWindowVisible(hwnd) != 0
            && shared().frames.load(Relaxed) == before
            && start.elapsed() < Duration::from_millis(40)
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn show(hwnd: HWND) {
    unsafe {
        let place = UI.with(|u| u.place.get());
        if is_mini() {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            let how = match (IsIconic(hwnd) != 0, IsWindowVisible(hwnd) != 0) {
                (true, _) => SW_RESTORE,
                (_, false) if place.maximized => SW_SHOWMAXIMIZED,
                _ => SW_SHOW,
            };
            ShowWindow(hwnd, how);
            SetForegroundWindow(hwnd);
            // Shown again while it was still the active window, as when it
            // leaves the mini mode, Windows makes it active without the
            // keyboard: the keys would come as Alt's, and only ding.
            SetFocus(hwnd);
        }
        SetTimer(hwnd, TIMER_SEEN, 1000, None);
        check_seen(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn hide(hwnd: HWND) {
    unsafe {
        remember(hwnd);
        KillTimer(hwnd, TIMER_SEEN);
        ShowWindow(hwnd, SW_HIDE);
        shared().seen.store(false, Relaxed);
    }
}

/// The hotkey brings the window up, and only hides it from in front.
unsafe fn toggle(hwnd: HWND, from_tray: bool) {
    unsafe {
        let up = IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0;
        // a click on the tray already took the focus away from it
        if up && (from_tray || is_mini() || GetForegroundWindow() == hwnd) {
            hide(hwnd);
        } else {
            show(hwnd);
        }
    }
}

unsafe fn switch_mode(hwnd: HWND) {
    unsafe {
        hide(hwnd);
        let mini = !is_mini();
        if mini {
            // leaves the maximized state, which a popup cannot have
            let mut wp = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..zeroed()
            };
            GetWindowPlacement(hwnd, &mut wp);
            wp.showCmd = SW_HIDE as u32;
            SetWindowPlacement(hwnd, &wp);
        }
        UI.with(|u| {
            let mut p = u.place.get();
            p.in_mini = mini;
            u.place.set(p);
            p.save(&config::place_path(&paths::data_dir()));
        });
        place_window(hwnd, mini);
        show(hwnd);
    }
}

/// Notes where the window is, for the next time.
unsafe fn remember(hwnd: HWND) {
    unsafe {
        let mut p = UI.with(|u| u.place.get());
        if IsWindowVisible(hwnd) == 0 {
            return;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        if is_mini() {
            p.mini = Some([r.left, r.top]);
        } else if IsIconic(hwnd) == 0 {
            p.maximized = IsZoomed(hwnd) != 0;
            if !p.maximized {
                p.full = Some([r.left, r.top, r.right - r.left, r.bottom - r.top]);
            }
        }
        UI.with(|u| u.place.set(p));
        p.save(&config::place_path(&paths::data_dir()));
    }
}

/// Can anyone see it? Asks Windows which window is on top at a few points.
unsafe fn check_seen(hwnd: HWND) {
    unsafe {
        let mut seen = IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0;
        if seen && GetForegroundWindow() != hwnd {
            let mut r: RECT = zeroed();
            GetWindowRect(hwnd, &mut r);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            seen = (0..9).any(|k| {
                let p = POINT {
                    x: r.left + w * (1 + 2 * (k % 3)) / 6,
                    y: r.top + h * (1 + 2 * (k / 3)) / 6,
                };
                WindowFromPoint(p) == hwnd
            });
        }
        shared().seen.store(seen, Relaxed);
    }
}

fn copy_text(to: &mut [u16], s: &str) {
    let end = to.len() - 1;
    for (d, c) in to[..end].iter_mut().zip(s.encode_utf16()) {
        *d = c;
    }
}

/// The icon by the clock: the watts, in their band's colour.
unsafe fn update_tray(hwnd: HWND, action: u32) {
    unsafe {
        let now = *shared().status.lock().unwrap_or_else(|e| e.into_inner());
        let (text, color, tip) = status(now);
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()).max(16);
        let px = surface::tray_icon(&text, color, size as usize);
        let mask = vec![0u8; (size * size) as usize]; // alpha decides
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: CreateBitmap(size, size, 1, 1, mask.as_ptr().cast()),
            hbmColor: CreateBitmap(size, size, 1, 32, px.as_ptr().cast()),
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(info.hbmMask);
        DeleteObject(info.hbmColor);

        let mut n = tray_data(hwnd);
        n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        n.uCallbackMessage = MSG_TRAY;
        n.hIcon = icon;
        copy_text(&mut n.szTip, &tip);
        // At logon the taskbar may not be there yet.
        if Shell_NotifyIconW(action, &n) == 0 && action == NIM_MODIFY {
            Shell_NotifyIconW(NIM_ADD, &n);
        }
        let old = UI.with(|u| u.tray.replace(icon));
        if !old.is_null() {
            DestroyIcon(old);
        }
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..unsafe { zeroed() }
    }
}

/// Said once: closing the window does not end aegis.
unsafe fn hint(hwnd: HWND) {
    let mut p = UI.with(|u| u.place.get());
    if std::mem::replace(&mut p.hinted, true) {
        return;
    }
    UI.with(|u| u.place.set(p));
    p.save(&config::place_path(&paths::data_dir()));
    let mut n = tray_data(hwnd);
    n.uFlags = NIF_INFO;
    copy_text(&mut n.szInfoTitle, "aegis sigue aquí");
    let key = hotkey_name().map_or(String::new(), |k| format!(" o {k}"));
    let text = format!("Clic en los vatios{key} para abrirla. Clic derecho para salir.");
    copy_text(&mut n.szInfo, &text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &n) };
}

fn hotkey_name() -> Option<String> {
    UI.with(|u| {
        let key = u.config.get()?.hotkey.as_ref()?;
        u.has_hotkey.get().then(|| key.2.clone())
    })
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let up = IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0;
        let key = hotkey_name().map_or(String::new(), |k| format!("\t{k}"));
        let first = format!("{}{key}", if up { "Ocultar" } else { "Mostrar" });
        let mode = if is_mini() {
            "Ventana completa"
        } else {
            "Modo mini"
        };
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, 1, wide(&first).as_ptr());
        AppendMenuW(m, MF_STRING, 2, wide(mode).as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, 3, wide("Salir").as_ptr());
        let mut p = zeroed();
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd); // or the menu would not close on a click outside
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(m, flags, p.x, p.y, 0, hwnd, null());
        DestroyMenu(m);
        match picked {
            1 if up => hide(hwnd),
            1 => show(hwnd),
            2 => switch_mode(hwnd),
            3 => {
                remember(hwnd);
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

fn set_hover(hwnd: HWND, b: Option<Button>) {
    let mut s = surface();
    if s.hover != b {
        s.hover = b;
        s.paint_title();
        let rect = RECT {
            left: 0,
            top: 0,
            right: s.w as i32,
            bottom: s.title_height(),
        };
        drop(s);
        unsafe { InvalidateRect(hwnd, &rect, 0) };
    }
}

/// The title bar's buttons answer as Windows' own, which gives the maximize
/// button its snap layouts.
fn button_of(code: WPARAM) -> Option<Button> {
    match code as u32 {
        HTCLOSE => Some(Button::Close),
        HTMAXBUTTON => Some(Button::Maximize),
        HTMINBUTTON => Some(Button::Minimize),
        HTHELP => Some(Button::Mini),
        _ => None,
    }
}

unsafe fn press(hwnd: HWND, b: Button) {
    unsafe {
        match b {
            Button::Close => {
                hide(hwnd);
                hint(hwnd);
            }
            Button::Minimize => {
                remember(hwnd);
                ShowWindow(hwnd, SW_MINIMIZE);
            }
            Button::Maximize if IsZoomed(hwnd) != 0 => {
                ShowWindow(hwnd, SW_RESTORE);
            }
            Button::Maximize => {
                remember(hwnd);
                ShowWindow(hwnd, SW_MAXIMIZE);
            }
            Button::Mini => switch_mode(hwnd),
        }
    }
}

unsafe fn hit_test(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if is_mini() {
            return HTCAPTION as LRESULT; // drag it from anywhere
        }
        let sides = DefWindowProcW(hwnd, WM_NCHITTEST, wp, lp);
        if sides != HTCLIENT as LRESULT {
            return sides;
        }
        let mut p = point(lp);
        ScreenToClient(hwnd, &mut p);
        let scale = UI.with(|u| u.scale.get());
        let s = surface();
        // Windows' own top border went with its title bar.
        if IsZoomed(hwnd) == 0 && p.y < (5.0 * scale) as i32 {
            let corner = (12.0 * scale) as i32;
            return match p.x {
                x if x < corner => HTTOPLEFT as LRESULT,
                x if x >= s.w as i32 - corner => HTTOPRIGHT as LRESULT,
                _ => HTTOP as LRESULT,
            };
        }
        let code = match s.button_at(p.x, p.y) {
            Some(Button::Close) => HTCLOSE,
            Some(Button::Maximize) => HTMAXBUTTON,
            Some(Button::Minimize) => HTMINBUTTON,
            Some(Button::Mini) => HTHELP,
            None if p.y < s.title_height() => HTCAPTION,
            None => HTCLIENT,
        };
        code as LRESULT
    }
}

fn point(lp: LPARAM) -> POINT {
    POINT {
        x: i32::from(lp as i16),
        y: i32::from((lp >> 16) as i16),
    }
}

/// Keys without a character. The rest arrive as `WM_CHAR`.
fn key(vk: WPARAM) -> Option<KeyCode> {
    Some(match vk as u16 {
        VK_LEFT => KeyCode::Left,
        VK_RIGHT => KeyCode::Right,
        VK_UP => KeyCode::Up,
        VK_DOWN => KeyCode::Down,
        VK_HOME => KeyCode::Home,
        VK_END => KeyCode::End,
        VK_PRIOR => KeyCode::PageUp,
        VK_NEXT => KeyCode::PageDown,
        VK_RETURN => KeyCode::Enter,
        VK_ESCAPE => KeyCode::Esc,
        VK_BACK => KeyCode::Backspace,
        _ => return None,
    })
}

fn send_key(code: KeyCode) {
    send(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // The whole window is ours, except the invisible side borders.
            WM_NCCALCSIZE if wp != 0 => {
                if !is_mini() {
                    let r = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                    let top = r.top;
                    DefWindowProcW(hwnd, msg, wp, lp);
                    // maximized, Windows pushes the borders off the screen
                    let off = if IsZoomed(hwnd) != 0 {
                        frame(GetDpiForWindow(hwnd) as f32 / 96.0)
                    } else {
                        0
                    };
                    r.top = top + off;
                    if off > 0 {
                        leave_taskbar_edge(hwnd, r);
                    }
                }
                return 0;
            }
            WM_NCHITTEST => return hit_test(hwnd, wp, lp),
            // Always "active": Windows drops the blur of an inactive window.
            WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, 1, -1),
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                paint(hwnd);
                return 0;
            }
            WM_SIZE => {
                if wp as u32 != SIZE_MINIMIZED {
                    relayout(hwnd);
                }
                check_seen(hwnd);
                return 0;
            }
            WM_GETMINMAXINFO if !is_mini() => {
                let scale = UI.with(|u| u.scale.get());
                let (x, y) = outer(hwnd, surface::MIN, scale);
                (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x, y };
                return 0;
            }
            WM_DPICHANGED => {
                let scale = (wp & 0xffff) as f32 / 96.0;
                UI.with(|u| u.scale.set(scale));
                let r = *(lp as *const RECT);
                let (w, h) = if is_mini() {
                    Surface::size_for(surface::MINI, scale, true)
                } else {
                    (r.right - r.left, r.bottom - r.top)
                };
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(hwnd, null_mut(), r.left, r.top, w, h, flags);
                relayout(hwnd);
                return 0;
            }
            WM_EXITSIZEMOVE => remember(hwnd),

            WM_NCMOUSEMOVE => {
                set_hover(hwnd, button_of(wp));
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
            }
            WM_NCMOUSELEAVE | WM_MOUSELEAVE => {
                UI.with(|u| u.pointer_cell.set(None));
                set_hover(hwnd, None);
            }
            WM_NCLBUTTONDOWN if button_of(wp).is_some() => {
                UI.with(|u| u.pressed.set(button_of(wp)));
                return 0;
            }
            WM_NCLBUTTONUP if button_of(wp).is_some() => {
                let down = UI.with(|u| u.pressed.take());
                if let Some(b) = button_of(wp).filter(|_| down == button_of(wp)) {
                    set_hover(hwnd, None);
                    press(hwnd, b);
                }
                return 0;
            }
            WM_NCLBUTTONDBLCLK if is_mini() => {
                switch_mode(hwnd);
                return 0;
            }
            // the second click of a quick pair on a button
            WM_NCLBUTTONDBLCLK if button_of(wp).is_some() => {
                UI.with(|u| u.pressed.set(button_of(wp)));
                return 0;
            }
            // The mini view is all caption, to be dragged: its right button
            // is the app's, which turns System's leader, as on Linux. The
            // window's menu stays on the tray icon.
            WM_NCRBUTTONUP if is_mini() => {
                send(Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Right),
                    column: 0,
                    row: 0,
                    modifiers: KeyModifiers::NONE,
                }));
                return 0;
            }
            WM_NCRBUTTONUP => {
                menu(hwnd);
                return 0;
            }
            // System's right click opens the menu of the app under it
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN => {
                let p = point(lp);
                let cell = surface().cell_at(p.x, p.y);
                let button = if msg == WM_RBUTTONDOWN {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                if let Some((column, row)) = cell {
                    send(Event::Mouse(MouseEvent {
                        kind: MouseEventKind::Down(button),
                        column,
                        row,
                        modifiers: KeyModifiers::NONE,
                    }));
                }
                return 0;
            }

            // Only from one cell to another, and only when the screen asks.
            WM_MOUSEMOVE if !is_mini() => {
                let p = point(lp);
                let cell = surface().cell_at(p.x, p.y);
                if UI.with(|u| u.pointer_cell.replace(cell)) != cell
                    && shared().motion.load(Relaxed)
                    && let Some((column, row)) = cell
                {
                    send(Event::Mouse(MouseEvent {
                        kind: MouseEventKind::Moved,
                        column,
                        row,
                        modifiers: KeyModifiers::NONE,
                    }));
                }
                return 0;
            }
            // A notch is 120; a touchpad sends less, so the rest is kept.
            WM_MOUSEWHEEL => {
                let mut p = point(lp); // on the screen, not the window
                ScreenToClient(hwnd, &mut p);
                let total = UI.with(|u| u.wheel.get()) + i32::from((wp >> 16) as i16);
                let steps = total / 120;
                UI.with(|u| u.wheel.set(total - steps * 120));
                let cell = if is_mini() {
                    // the whole mini window turns, its margin too, but only
                    // with the pointer on it
                    let s = surface();
                    let on = (0..s.w as i32).contains(&p.x) && (0..s.h as i32).contains(&p.y);
                    on.then_some((0, 0))
                } else {
                    surface().cell_at(p.x, p.y)
                };
                if let Some((column, row)) = cell {
                    // forward, away from the user, is up
                    let kind = if steps > 0 {
                        MouseEventKind::ScrollUp
                    } else {
                        MouseEventKind::ScrollDown
                    };
                    for _ in 0..steps.unsigned_abs() {
                        send(Event::Mouse(MouseEvent {
                            kind,
                            column,
                            row,
                            modifiers: KeyModifiers::NONE,
                        }));
                    }
                }
                return 0;
            }
            // Without Alt (bit 29), a system key is one that came while the
            // window was active without the keyboard: it takes it back, and the
            // key is an ordinary one.
            WM_SYSKEYDOWN | WM_SYSCHAR if lp & (1 << 29) == 0 => {
                SetFocus(hwnd);
                let ordinary = if msg == WM_SYSKEYDOWN {
                    WM_KEYDOWN
                } else {
                    WM_CHAR
                };
                return wndproc(hwnd, ordinary, wp, lp);
            }
            WM_KEYDOWN => {
                if let Some(k) = key(wp) {
                    send_key(k);
                    return 0;
                }
            }
            WM_CHAR => {
                match char::from_u32(wp as u32) {
                    Some(c) if !c.is_control() => send_key(KeyCode::Char(c)),
                    _ => {}
                }
                return 0;
            }
            WM_SETFOCUS => {
                send(Event::FocusGained);
                check_seen(hwnd);
            }
            WM_KILLFOCUS => {
                send(Event::FocusLost);
                check_seen(hwnd);
            }
            WM_TIMER if wp == TIMER_SEEN => {
                check_seen(hwnd);
                return 0;
            }

            WM_HOTKEY => {
                toggle(hwnd, false);
                return 0;
            }
            MSG_SHOW => {
                show(hwnd);
                return 0;
            }
            MSG_HIDE => {
                press(hwnd, Button::Close);
                return 0;
            }
            MSG_STATUS => {
                update_tray(hwnd, NIM_MODIFY);
                return 0;
            }
            MSG_TRAY => {
                match lp as u32 {
                    WM_LBUTTONUP => toggle(hwnd, true),
                    WM_RBUTTONUP => menu(hwnd),
                    _ => {}
                }
                return 0;
            }
            // Explorer restarted, and the icon went with it.
            m if m != 0 && m == UI.with(|u| u.taskbar_created.get()) => {
                update_tray(hwnd, NIM_ADD);
                return 0;
            }

            WM_CLOSE => {
                press(hwnd, Button::Close);
                return 0;
            }
            WM_ENDSESSION if wp != 0 => remember(hwnd),
            WM_DESTROY => {
                Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// A taskbar that hides itself only comes back if the mouse can reach its
/// edge, so a maximized window stops two pixels short of it.
unsafe fn leave_taskbar_edge(hwnd: HWND, r: &mut RECT) {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        let hides = |edge: u32| {
            let mut bar = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                uEdge: edge,
                rc: info.rcMonitor,
                ..zeroed()
            };
            SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut bar) != 0
        };
        let mut any = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            ..zeroed()
        };
        if SHAppBarMessage(ABM_GETSTATE, &mut any) as u32 & ABS_AUTOHIDE == 0 {
            return;
        }
        // Windows 11 may not say which edge; there it is always the bottom.
        if hides(ABE_TOP) {
            r.top += 2;
        } else if hides(ABE_LEFT) {
            r.left += 2;
        } else if hides(ABE_RIGHT) {
            r.right -= 2;
        } else {
            r.bottom -= 2;
        }
    }
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let s = surface();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: s.w as i32,
                biHeight: -(s.h as i32), // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            ..zeroed()
        };
        // Clipped to what changed by BeginPaint.
        SetDIBitsToDevice(
            dc,
            0,
            0,
            s.w as u32,
            s.h as u32,
            0,
            0,
            0,
            s.h as u32,
            s.px.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        );
        drop(s);
        EndPaint(hwnd, &ps);
    }
}
