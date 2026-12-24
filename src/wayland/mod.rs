//! aegis in a window of its own on Linux (`aegis-app`), as `win` does on
//! Windows: the same screens on a blurred background, an icon by the clock
//! with the watts, and a mini mode that stays on top.
//!
//! One process stays; hiding only takes its window away, so it comes back as
//! it was. `aegis-app --toggle`, on a key of the compositor, shows and hides
//! it: a second `aegis-app` hands its order to the first over a socket.
//!
//! Two threads, as on Windows: this one talks to the compositor and never
//! draws; the app thread runs the usual event loop (`app::run_in`), draws into
//! `Surface` and asks for a repaint.

mod tray;

use crate::app::{self, Host, Now};
use crate::tariff::Tariff;
use crate::theme::palette;
use crate::ui::wave::Bands;
use crate::visibility::{self, Seen, Visibility};
use crate::window::config::{self, Config, Place};
use crate::window::surface::{self, Area, Button, Cells, Surface};
use crate::{niri, paths};
use ratatui::Terminal;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent as Key, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use sctk::background_effect::{BackgroundEffectHandler, BackgroundEffectState};
use sctk::compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region};
use sctk::output::{OutputHandler, OutputState};
use sctk::reexports::calloop::channel::{self as queue, Event as Queued};
use sctk::reexports::calloop::{EventLoop, LoopHandle};
use sctk::reexports::calloop_wayland_source::WaylandSource;
use sctk::reexports::client::globals::registry_queue_init;
use sctk::reexports::client::protocol::{
    wl_keyboard::WlKeyboard, wl_output, wl_output::WlOutput, wl_pointer::WlPointer,
    wl_seat::WlSeat, wl_shm, wl_surface::WlSurface,
};
use sctk::reexports::client::{Connection, QueueHandle};
use sctk::reexports::protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::Capability as Effects,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use sctk::reexports::protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use sctk::seat::pointer::{
    AxisScroll, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec,
    ThemedPointer,
};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use sctk::shell::xdg::XdgShell;
use sctk::shell::xdg::window::{Window, WindowConfigure, WindowDecorations, WindowHandler};
use sctk::shm::slot::{Buffer, SlotPool};
use sctk::shm::{Shm, ShmHandler};
use smithay_client_toolkit as sctk;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
/// The strip along the window's edge that resizes it, and its corners.
const GRIP: f64 = 6.0;
const CORNER: f64 = 18.0;
/// The mini window's rounded corners.
const ROUND: i32 = 12;
/// From the screen's top right corner, under a bar.
const MINI_GAP: (i32, i32) = (16, 56);

/// What the compositor's thread is asked to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Msg {
    /// The app thread drew something.
    Redraw,
    Status(Option<Now>),
    /// The key: hide it, or bring it here.
    Toggle,
    /// A click on the icon by the clock.
    Flip,
    Show,
    /// Mini ↔ full.
    Mode,
    /// `q`, after the app decided it is not text.
    Hide,
    Quit,
}

/// What both threads touch.
struct Shared {
    surface: &'static Mutex<Surface>,
    shown: AtomicBool,
    mini: AtomicBool,
    /// The screen wants the pointer's moves (Home's eye).
    motion: AtomicBool,
    /// Counts drawn frames, so a resize can wait for its own.
    frames: AtomicU32,
}

/// `hidden`: start by the clock only. `toggle`: from the key.
pub fn run(hidden: bool, toggle: bool) -> io::Result<()> {
    let order = match (toggle, hidden) {
        (true, _) => "toggle",
        (_, true) => "",
        _ => "show",
    };
    let Some(listener) = only_one(order)? else {
        return Ok(());
    };
    let conn = Connection::connect_to_env().map_err(|e| {
        io::Error::other(format!("no Wayland ({e}); aegis also runs in a terminal"))
    })?;
    let (globals, mut queue) = registry_queue_init(&conn).map_err(io::Error::other)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(io::Error::other)?;
    let (to_ui, from_app) = queue::channel();

    let data_dir = paths::data_dir();
    std::fs::create_dir_all(&data_dir)?;
    let place = Place::load(&config::place_path(&data_dir));
    let config = Config::load(&paths::config_dir().join("window"));
    let shared = Arc::new(Shared {
        surface: Box::leak(Box::new(Mutex::new(Surface::new(config.opacity)))),
        shown: AtomicBool::new(false),
        mini: AtomicBool::new(place.in_mini),
        motion: AtomicBool::new(false),
        frames: AtomicU32::new(0),
    });
    let shm = Shm::bind(&globals, &qh).map_err(io::Error::other)?;
    let (events, rx) = channel();
    let mut app = App {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(io::Error::other)?,
        xdg: XdgShell::bind(&globals, &qh).map_err(io::Error::other)?,
        layers: LayerShell::bind(&globals, &qh).ok(),
        effects: BackgroundEffectState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm).map_err(io::Error::other)?,
        shm,
        qh,
        conn: conn.clone(),
        handle: event_loop.handle(),
        shared: shared.clone(),
        events,
        data_dir,
        place,
        tray: tray::start(to_ui.clone(), place.in_mini),
        shell: None,
        effect: None,
        ready: false,
        size: (0, 0),
        scale: 1,
        buffers: Vec::new(),
        damage: None,
        waiting: false,
        again: false,
        seat: None,
        keyboard: None,
        mods: Modifiers::default(),
        pointer: None,
        pressed: None,
        click: None,
        drag: None,
        pointer_cell: None,
        scrolled: 0.0,
        screen: [0; 4],
        quit: false,
    };
    // Screens and what the compositor can do, before anything is shown.
    for _ in 0..2 {
        queue.roundtrip(&mut app).map_err(io::Error::other)?;
    }
    if !app.can_blur() {
        app.surface().make_solid();
    }

    let handle = event_loop.handle();
    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|e| io::Error::other(e.to_string()))?;
    handle
        .insert_source(from_app, |e, _, app| {
            if let Queued::Msg(m) = e {
                app.on_msg(m);
            }
        })
        .map_err(|e| io::Error::other(e.to_string()))?;
    let orders = to_ui.clone();
    std::thread::spawn(move || listen(&listener, &orders));
    std::thread::spawn(move || {
        if let Err(e) = app_thread(shared, rx, to_ui.clone()) {
            eprintln!("aegis-app: {e}");
        }
        // Without its screens the window is of no use.
        let _ = to_ui.send(Msg::Quit);
    });

    if hidden {
        app.send(Event::FocusLost); // or it would animate by the clock
    } else {
        app.show();
    }
    while !app.quit {
        event_loop
            .dispatch(None, &mut app)
            .map_err(io::Error::other)?;
    }
    Ok(())
}

/// Becomes the one that stays, or hands `order` to the one that is there.
fn only_one(order: &str) -> io::Result<Option<UnixListener>> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let dir = dir.ok_or_else(|| io::Error::other("$XDG_RUNTIME_DIR is not set"))?;
    let path = dir.join("aegis-app.sock");
    if let Ok(mut other) = UnixStream::connect(&path) {
        other.write_all(order.as_bytes())?;
        return Ok(None);
    }
    let _ = std::fs::remove_file(&path); // of one that was killed
    UnixListener::bind(&path).map(Some)
}

fn listen(listener: &UnixListener, to: &queue::Sender<Msg>) {
    for mut s in listener.incoming().flatten() {
        let mut order = String::new();
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = (&mut s).take(16).read_to_string(&mut order);
        let msg = match order.as_str() {
            "toggle" => Msg::Toggle,
            "show" => Msg::Show,
            _ => continue,
        };
        if to.send(msg).is_err() {
            return;
        }
    }
}

fn app_thread(
    shared: Arc<Shared>,
    events: Receiver<Event>,
    to: queue::Sender<Msg>,
) -> io::Result<()> {
    let (drawn, redraw) = (shared.clone(), to.clone());
    let backend = Cells {
        surface: shared.surface,
        flush: move |_: &mut Surface| {
            drawn.frames.fetch_add(1, Relaxed);
            if drawn.shown.load(Relaxed) {
                let _ = redraw.send(Msg::Redraw);
            }
        },
    };
    let mut host = Screen {
        shared,
        events,
        to,
        now: None,
        visible: visibility::watch(),
    };
    app::run_in(
        &mut Terminal::new(backend)?,
        &mut host,
        paths::csv(),
        paths::data_dir(),
        Tariff::load(&paths::tariff()),
        Bands::load(&paths::panel()),
    )
}

/// The event loop's view of the window.
struct Screen {
    shared: Arc<Shared>,
    events: Receiver<Event>,
    to: queue::Sender<Msg>,
    now: Option<Now>,
    visible: Visibility,
}

impl Host for Screen {
    fn poll(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        match self.events.recv_timeout(timeout) {
            Ok(e) => Ok(Some(e)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(e) => Err(io::Error::other(e)),
        }
    }

    fn seen(&self) -> Seen {
        if !self.shared.shown.load(Relaxed) {
            Seen::Hidden
        } else if self.mini() {
            Seen::Visible
        } else {
            self.visible.get()
        }
    }

    fn mini(&self) -> bool {
        self.shared.mini.load(Relaxed)
    }

    fn now(&mut self, now: Option<Now>) {
        if self.now != now {
            self.now = now;
            let _ = self.to.send(Msg::Status(now));
        }
    }

    fn quit(&mut self) -> bool {
        let _ = self.to.send(Msg::Hide);
        false
    }

    fn want_motion(&mut self, on: bool) {
        self.shared.motion.store(on, Relaxed);
    }

    fn wakes(&self) -> bool {
        true
    }
}

enum Shell {
    Full(Window),
    Mini(LayerSurface),
}

impl Shell {
    fn wl(&self) -> &WlSurface {
        match self {
            Shell::Full(w) => w.wl_surface(),
            Shell::Mini(l) => l.wl_surface(),
        }
    }
}

/// The mini window being dragged: where in it the pointer took it, and where
/// it was then.
struct Drag {
    grab: (f64, f64),
    from: [i32; 2],
}

struct App {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    xdg: XdgShell,
    layers: Option<LayerShell>,
    effects: BackgroundEffectState,
    shm: Shm,
    pool: SlotPool,
    qh: QueueHandle<App>,
    conn: Connection,
    handle: LoopHandle<'static, App>,

    shared: Arc<Shared>,
    events: Sender<Event>,
    data_dir: PathBuf,
    place: Place,
    tray: Option<ksni::blocking::Handle<tray::Watts>>,

    /// `None` while hidden.
    shell: Option<Shell>,
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    /// The compositor has said its size.
    ready: bool,
    /// Logical pixels; the buffers are `scale` times that.
    size: (i32, i32),
    scale: i32,
    /// Each with what changed since it was last filled.
    buffers: Vec<(Buffer, Option<Area>)>,
    /// What changed since the last commit.
    damage: Option<Area>,
    /// A frame is on its way to the screen, and whether another is due.
    waiting: bool,
    again: bool,

    seat: Option<WlSeat>,
    keyboard: Option<WlKeyboard>,
    mods: Modifiers,
    pointer: Option<ThemedPointer>,
    pressed: Option<Button>,
    click: Option<(Instant, f64, f64)>,
    drag: Option<Drag>,
    /// The cell the pointer was last reported on, so a move inside a cell
    /// sends nothing.
    pointer_cell: Option<(u16, u16)>,
    /// What was scrolled and is not yet a step, in steps.
    scrolled: f64,
    /// The mini window's screen: x, y, width, height.
    screen: [i32; 4],
    quit: bool,
}

fn join(a: Option<Area>, b: Option<Area>) -> Option<Area> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, b) => a.or(b),
    }
}

impl App {
    fn surface(&self) -> MutexGuard<'static, Surface> {
        let s: &'static Mutex<Surface> = self.shared.surface;
        s.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, e: Event) {
        let _ = self.events.send(e);
    }

    fn is_mini(&self) -> bool {
        self.shared.mini.load(Relaxed)
    }

    fn can_blur(&self) -> bool {
        let can = self.effects.capabilities();
        can.is_some_and(|c| c.contains(Effects::Blur))
    }

    fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Redraw => self.draw(),
            Msg::Status(now) => {
                if let Some(t) = &self.tray {
                    t.update(|t| t.now = now);
                }
            }
            Msg::Toggle => match &self.shell {
                // On another workspace, it comes here instead.
                Some(Shell::Full(_)) if niri::bring(&self.data_dir) == Some(true) => {}
                Some(_) => self.hide(),
                None => self.show(),
            },
            Msg::Flip if self.shell.is_some() => self.hide(),
            Msg::Flip => self.show(),
            Msg::Show if matches!(self.shell, Some(Shell::Full(_))) => niri::focus(),
            Msg::Show => self.show(),
            Msg::Mode => self.switch_mode(),
            Msg::Hide => self.hide(),
            Msg::Quit => {
                self.hide();
                self.quit = true;
            }
        }
    }

    fn show(&mut self) {
        if self.shell.is_some() {
            return;
        }
        let surface = self.compositor.create_surface(&self.qh);
        self.ready = false;
        self.waiting = false;
        self.again = false;
        self.scale = 1;
        let mut output = None;
        if self.is_mini() {
            self.size = Surface::size_for(surface::MINI, 1.0, true);
            output = self.mini_screen();
        }
        let shell = match &self.layers {
            Some(layers) if self.is_mini() => {
                let (w, h) = self.size;
                let (x, y) = self.mini_at();
                let l = layers.create_layer_surface(
                    &self.qh,
                    surface,
                    Layer::Overlay,
                    Some("aegis-mini"),
                    output.as_ref(),
                );
                l.set_anchor(Anchor::TOP | Anchor::LEFT);
                l.set_size(w as u32, h as u32);
                l.set_margin(y, 0, 0, x);
                // from the screen's edge, over the bars
                l.set_exclusive_zone(-1);
                // never takes the keyboard from a game
                l.set_keyboard_interactivity(KeyboardInteractivity::None);
                l.commit();
                Shell::Mini(l)
            }
            _ => {
                self.shared.mini.store(false, Relaxed);
                let size = niri::open_size(&self.data_dir);
                let (min_w, min_h) = Surface::size_for(surface::MIN, 1.0, false);
                let (w, h) = size.map_or_else(
                    || match self.place.full {
                        Some([_, _, w, h]) => (w, h),
                        None => Surface::size_for(surface::DEFAULT, 1.0, false),
                    },
                    |(w, h)| (w as i32, h as i32),
                );
                self.size = (w.max(min_w), h.max(min_h));
                let w = self
                    .xdg
                    .create_window(surface, WindowDecorations::RequestClient, &self.qh);
                w.set_title("aegis");
                w.set_app_id(niri::APP_ID);
                w.set_min_size(Some((min_w as u32, min_h as u32)));
                w.commit();
                niri::settle(self.data_dir.clone(), size);
                Shell::Full(w)
            }
        };
        self.effect = self
            .effects
            .get_background_effect(shell.wl(), &self.qh)
            .ok()
            .filter(|_| self.can_blur());
        self.shell = Some(shell);
        self.shared.shown.store(true, Relaxed);
        self.tell_tray();
    }

    fn hide(&mut self) {
        match &self.shell {
            None => return,
            Some(Shell::Full(_)) => {
                niri::remember(&self.data_dir);
                if !self.surface().maximized {
                    self.place.full = Some([0, 0, self.size.0, self.size.1]);
                }
            }
            Some(Shell::Mini(_)) => {}
        }
        self.place.save(&config::place_path(&self.data_dir));
        self.shared.shown.store(false, Relaxed);
        if let Some(e) = self.effect.take() {
            e.destroy();
        }
        self.shell = None;
        self.ready = false;
        self.buffers.clear();
        self.pressed = None;
        self.drag = None;
        self.send(Event::FocusLost);
        self.tell_tray();
    }

    fn switch_mode(&mut self) {
        if self.layers.is_none() {
            return;
        }
        self.hide();
        self.place.in_mini = !self.is_mini();
        self.shared.mini.store(self.place.in_mini, Relaxed);
        self.place.save(&config::place_path(&self.data_dir));
        self.show();
    }

    fn tell_tray(&self) {
        let (shown, mini) = (self.shell.is_some(), self.is_mini());
        if let Some(t) = &self.tray {
            t.update(|t| (t.shown, t.mini) = (shown, mini));
        }
    }

    /// Every screen: its handle, and where it is among the others.
    fn screens(&self) -> Vec<(WlOutput, [i32; 4])> {
        let outputs = self.outputs.outputs();
        outputs
            .filter_map(|o| {
                let i = self.outputs.info(&o)?;
                let ((x, y), (w, h)) = (i.logical_position?, i.logical_size?);
                Some((o, [x, y, w, h]))
            })
            .collect()
    }

    /// The mini window's screen. Its place is kept among all of them; a screen
    /// that is gone does not take it along: then it goes to the corner of the
    /// focused one.
    fn mini_screen(&mut self) -> Option<WlOutput> {
        let screens = self.screens();
        let (w, h) = self.size;
        if let Some([x, y]) = self.place.mini
            && let Some((o, at)) = screens
                .iter()
                .find(|(_, s)| holds(*s, (x + w / 2, y + h / 2)))
        {
            self.screen = *at;
            return Some(o.clone());
        }
        let focused = niri::focused_output();
        let named = |o: &WlOutput| self.outputs.info(o).and_then(|i| i.name);
        let (o, at) = screens
            .iter()
            .find(|(o, _)| focused.is_some() && named(o) == focused)
            .or(screens.first())?;
        self.screen = *at;
        self.place.mini = Some([at[0] + at[2] - w - MINI_GAP.0, at[1] + MINI_GAP.1]);
        Some(o.clone())
    }

    /// The mini window's margins on its screen.
    fn mini_at(&self) -> (i32, i32) {
        let [x, y] = self.place.mini.unwrap_or_default();
        (x - self.screen[0], y - self.screen[1])
    }

    /// Fits the surface to the window, and waits a moment for the app thread
    /// to fill it, so a resize does not flash empty.
    fn relayout(&mut self) {
        let Some(shell) = &self.shell else { return };
        let (w, h) = self.size;
        if self.effect.is_some()
            && let Ok(region) = Region::new(&self.compositor)
        {
            if matches!(shell, Shell::Mini(_)) {
                for y in 0..h {
                    let x = inset(y, h);
                    region.add(x, y, w - 2 * x, 1);
                }
            } else {
                region.add(0, 0, w, h);
            }
            if let Some(e) = &self.effect {
                e.set_blur_region(Some(region.wl_region()));
            }
        }
        shell.wl().set_buffer_scale(self.scale);
        self.buffers.clear();
        let (pw, ph) = ((w * self.scale) as usize, (h * self.scale) as usize);
        let before = {
            let mut s = self.surface();
            s.layout(pw, ph, self.scale as f32, self.is_mini());
            self.shared.frames.load(Relaxed)
        };
        self.send(Event::Resize(0, 0));
        let start = Instant::now();
        while self.shared.frames.load(Relaxed) == before
            && start.elapsed() < Duration::from_millis(40)
        {
            std::thread::sleep(Duration::from_micros(500));
        }
        self.waiting = false;
        self.draw();
    }

    /// Hands what changed to the compositor, at most once per screen refresh.
    fn draw(&mut self) {
        let Some(shell) = self.shell.as_ref().filter(|_| self.ready) else {
            return;
        };
        if self.waiting {
            self.again = true;
            return;
        }
        let mut s = self.surface();
        let mini = matches!(shell, Shell::Mini(_));
        let all = (0, 0, s.w, s.h);
        let fresh = s.take_dirty().map(|d| if mini { all } else { d });
        self.damage = join(self.damage, fresh);
        for b in &mut self.buffers {
            b.1 = join(b.1, fresh);
        }
        let Some((l, t, r, b)) = self.damage else {
            return;
        };
        let free = self
            .buffers
            .iter()
            .position(|b| self.pool.canvas(&b.0).is_some());
        let k = match free {
            Some(k) => k,
            None if self.buffers.len() < 3 => {
                let (w, h) = (s.w as i32, s.h as i32);
                let new = self
                    .pool
                    .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888);
                let Ok((buffer, _)) = new else { return };
                self.buffers.push((buffer, Some(all)));
                self.buffers.len() - 1
            }
            None => return, // all in use; what is due stays in `damage`
        };
        let (buffer, stale) = &mut self.buffers[k];
        let Some(canvas) = self.pool.canvas(buffer) else {
            return;
        };
        if let Some((l, t, r, b)) = stale.take() {
            for y in t..b.min(s.h) {
                let row = y * s.w;
                let from = &s.px[row + l..row + r.min(s.w)];
                let to = canvas[(row + l) * 4..].as_chunks_mut::<4>().0.iter_mut();
                for (to, px) in to.zip(from) {
                    to.copy_from_slice(&px.to_le_bytes());
                }
            }
        }
        if mini {
            round(canvas, s.w as i32, s.h as i32, self.scale);
        }
        drop(s);
        let wl = shell.wl();
        wl.damage_buffer(l as i32, t as i32, (r - l) as i32, (b - t) as i32);
        wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        if buffer.attach_to(wl).is_ok() {
            wl.commit();
            self.damage = None;
            self.waiting = true;
        }
    }

    fn press(&mut self, b: Button) {
        let Some(Shell::Full(w)) = &self.shell else {
            return;
        };
        match b {
            Button::Close | Button::Minimize => self.hide(),
            Button::Mini => self.switch_mode(),
            Button::Maximize if self.surface().maximized => w.unset_maximized(),
            Button::Maximize => {
                niri::remember(&self.data_dir);
                w.set_maximized();
            }
        }
    }

    fn on_key(&mut self, e: &KeyEvent) {
        let code = match e.keysym {
            Keysym::Left | Keysym::KP_Left => KeyCode::Left,
            Keysym::Right | Keysym::KP_Right => KeyCode::Right,
            Keysym::Up | Keysym::KP_Up => KeyCode::Up,
            Keysym::Down | Keysym::KP_Down => KeyCode::Down,
            Keysym::Home | Keysym::KP_Home => KeyCode::Home,
            Keysym::End | Keysym::KP_End => KeyCode::End,
            Keysym::Page_Up | Keysym::KP_Page_Up => KeyCode::PageUp,
            Keysym::Page_Down | Keysym::KP_Page_Down => KeyCode::PageDown,
            Keysym::Return | Keysym::KP_Enter => KeyCode::Enter,
            Keysym::Escape => KeyCode::Esc,
            Keysym::BackSpace => KeyCode::Backspace,
            _ if self.mods.ctrl || self.mods.alt || self.mods.logo => return,
            _ => match e.utf8.as_ref().and_then(|s| s.chars().next()) {
                Some(c) if !c.is_control() => KeyCode::Char(c),
                _ => return,
            },
        };
        self.send(Event::Key(Key::new(code, KeyModifiers::NONE)));
    }

    /// The side or corner under the pointer that resizes the window.
    fn edge_at(&self, (x, y): (f64, f64)) -> Option<ResizeEdge> {
        if self.is_mini() || self.surface().maximized {
            return None;
        }
        edge((x, y), (self.size.0.into(), self.size.1.into()))
    }

    fn button_at(&self, (x, y): (f64, f64)) -> Option<Button> {
        let k = f64::from(self.scale);
        self.surface().button_at((x * k) as i32, (y * k) as i32)
    }

    fn set_hover(&mut self, b: Option<Button>) {
        let mut s = self.surface();
        if s.hover != b {
            s.hover = b;
            s.paint_title();
            drop(s);
            self.draw();
        }
    }

    fn set_cursor(&self, at: (f64, f64)) {
        let icon = match self.edge_at(at) {
            Some(ResizeEdge::Top) => CursorIcon::NResize,
            Some(ResizeEdge::Bottom) => CursorIcon::SResize,
            Some(ResizeEdge::Left) => CursorIcon::WResize,
            Some(ResizeEdge::Right) => CursorIcon::EResize,
            Some(ResizeEdge::TopLeft) => CursorIcon::NwResize,
            Some(ResizeEdge::TopRight) => CursorIcon::NeResize,
            Some(ResizeEdge::BottomLeft) => CursorIcon::SwResize,
            Some(ResizeEdge::BottomRight) => CursorIcon::SeResize,
            _ => CursorIcon::Default,
        };
        if let Some(p) = &self.pointer {
            let _ = p.set_cursor(&self.conn, icon);
        }
    }

    fn double_click(&mut self, (x, y): (f64, f64)) -> bool {
        let near = |t: Instant, a: f64, b: f64| {
            t.elapsed() < Duration::from_millis(400) && (a - x).abs() < 5.0 && (b - y).abs() < 5.0
        };
        let double = self.click.is_some_and(|(t, a, b)| near(t, a, b));
        self.click = (!double).then(|| (Instant::now(), x, y));
        double
    }

    fn on_press(&mut self, at: (f64, f64), serial: u32) {
        if self.is_mini() {
            if self.double_click(at) {
                self.switch_mode();
            } else {
                self.drag = Some(Drag {
                    grab: at,
                    from: self.place.mini.unwrap_or_default(),
                });
            }
            return;
        }
        self.pressed = self.button_at(at);
        let edge = self.edge_at(at);
        let k = f64::from(self.scale);
        let cell = self.surface().cell_at((at.0 * k) as i32, (at.1 * k) as i32);
        let Some(Shell::Full(w)) = &self.shell else {
            return;
        };
        if let (Some(edge), Some(seat)) = (edge, &self.seat) {
            self.pressed = None;
            w.resize(seat, serial, edge);
        } else if self.pressed.is_some() {
            // acts on release
        } else if let Some((column, row)) = cell {
            self.send(Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        } else if self.double_click(at) {
            self.press(Button::Maximize);
        } else if let (Some(Shell::Full(w)), Some(seat)) = (&self.shell, &self.seat) {
            w.move_(seat, serial);
        }
    }

    /// The cell under a point of the window, outside the mini mode.
    fn cell_at(&self, (x, y): (f64, f64)) -> Option<(u16, u16)> {
        if self.is_mini() {
            return None;
        }
        let k = f64::from(self.scale);
        self.surface().cell_at((x * k) as i32, (y * k) as i32)
    }

    /// The pointer's moves, only when the screen asked for them and only
    /// from one cell to another.
    fn moved(&mut self, at: (f64, f64)) {
        let cell = self.cell_at(at);
        if cell == self.pointer_cell {
            return;
        }
        self.pointer_cell = cell;
        if let Some((column, row)) = cell.filter(|_| self.shared.motion.load(Relaxed)) {
            self.send(Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        }
    }

    /// One wheel step is one event.
    fn wheel(&mut self, at: (f64, f64), v: AxisScroll) {
        let steps = wheel_steps(&mut self.scrolled, v);
        // the whole mini window turns, its margin too
        let cell = if self.is_mini() {
            Some((0, 0))
        } else {
            self.cell_at(at)
        };
        let Some((column, row)) = cell else {
            return;
        };
        let kind = if steps > 0 {
            MouseEventKind::ScrollDown
        } else {
            MouseEventKind::ScrollUp
        };
        for _ in 0..steps.unsigned_abs() {
            self.send(Event::Mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        }
    }

    /// While a button is down, the pointer's position keeps counting from
    /// where the window was when it went down.
    fn drag_to(&mut self, (x, y): (f64, f64)) {
        let Some(d) = &self.drag else { return };
        let to = [
            d.from[0] + (x - d.grab.0) as i32,
            d.from[1] + (y - d.grab.1) as i32,
        ];
        if self.place.mini != Some(to) {
            self.place.mini = Some(to);
            self.move_mini();
        }
    }

    fn move_mini(&self) {
        if let Some(Shell::Mini(l)) = &self.shell {
            let (x, y) = self.mini_at();
            l.set_margin(y, 0, 0, x);
            l.commit();
        }
    }

    /// Dropped on another screen it goes there; half outside all of them, it
    /// comes back in.
    fn drop_mini(&mut self) {
        if self.drag.take().is_none() {
            return;
        }
        let (w, h) = self.size;
        let [x, y] = self.place.mini.unwrap_or_default();
        let screens = self.screens();
        let on = screens
            .iter()
            .map(|(_, s)| *s)
            .find(|s| holds(*s, (x + w / 2, y + h / 2)))
            .unwrap_or(self.screen);
        self.place.mini = Some(keep_in(on, (x, y), (w, h)));
        self.place.save(&config::place_path(&self.data_dir));
        if on == self.screen {
            self.move_mini();
        } else {
            self.hide();
            self.show();
        }
    }
}

/// `[x, y, width, height]` of a screen, and a point.
fn holds([x, y, w, h]: [i32; 4], (px, py): (i32, i32)) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

fn keep_in([sx, sy, sw, sh]: [i32; 4], (x, y): (i32, i32), (w, h): (i32, i32)) -> [i32; 2] {
    [x.min(sx + sw - w).max(sx), y.min(sy + sh - h).max(sy)]
}

fn edge((x, y): (f64, f64), (w, h): (f64, f64)) -> Option<ResizeEdge> {
    let near = |v: f64, size: f64, d: f64| (v < d, v >= size - d);
    let ((l, r), (t, b)) = (near(x, w, GRIP), near(y, h, GRIP));
    if !(l || r || t || b) {
        return None;
    }
    let ((cl, cr), (ct, cb)) = (near(x, w, CORNER), near(y, h, CORNER));
    Some(match (cl, cr, ct, cb) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (_, true, true, _) => ResizeEdge::TopRight,
        (true, _, _, true) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        _ if t => ResizeEdge::Top,
        _ if b => ResizeEdge::Bottom,
        _ if l => ResizeEdge::Left,
        _ => ResizeEdge::Right,
    })
}

/// How far a rounded rectangle's row `y` starts from its side.
fn inset(y: i32, h: i32) -> i32 {
    let from_end = y.min(h - 1 - y);
    if from_end >= ROUND {
        return 0;
    }
    let (r, dy) = (f64::from(ROUND), f64::from(ROUND - from_end) - 0.5);
    (r - (r * r - dy * dy).sqrt()).round() as i32
}

/// Whole steps in a scroll; the rest waits in `left`. A wheel of high
/// resolution tells a step in parts (a Logitech's, 15 of 120 at a time), and
/// a touchpad in pixels.
fn wheel_steps(left: &mut f64, v: AxisScroll) -> i32 {
    const STEP_PX: f64 = 24.0;
    let moved = if v.value120 != 0 {
        f64::from(v.value120) / 120.0
    } else if v.discrete != 0 {
        f64::from(v.discrete)
    } else {
        v.absolute / STEP_PX
    };
    if moved * *left < 0.0 {
        *left = 0.0; // it turned back
    }
    *left += moved;
    let steps = left.trunc();
    *left -= steps;
    steps as i32
}

/// The mini window's corners and its thin neon edge: no compositor draws them
/// around a layer.
fn round(canvas: &mut [u8], w: i32, h: i32, scale: i32) {
    let (r, g, b) = palette::channels(palette::EDGE);
    let edge = [b, g, r, 255].map(f64::from);
    let (rad, line) = (f64::from(ROUND * scale), f64::from(scale));
    let band = ROUND * scale;
    for y in 0..h {
        for x in 0..w {
            // only the border and the corners
            let side = x < band || x >= w - band;
            if !side && y >= scale && y < h - scale {
                continue;
            }
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let dx = (rad - px).max(px - (f64::from(w) - rad)).max(0.0);
            let dy = (rad - py).max(py - (f64::from(h) - rad)).max(0.0);
            // distance inwards from the rounded outline
            let inside = if dx > 0.0 && dy > 0.0 {
                rad - dx.hypot(dy)
            } else {
                rad - dx.max(dy)
            };
            let cover = (inside + 0.5).clamp(0.0, 1.0);
            let on_line = (line + 0.5 - inside).clamp(0.0, 1.0);
            if cover >= 1.0 && on_line <= 0.0 {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            for (c, e) in canvas[i..i + 4].iter_mut().zip(edge) {
                let v = f64::from(*c) * (1.0 - on_line) + e * on_line;
                *c = (v * cover) as u8;
            }
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        scale: i32,
    ) {
        let ours = self.shell.as_ref().is_some_and(|s| s.wl() == surface);
        if ours && scale != self.scale {
            self.scale = scale.max(1);
            if self.ready {
                self.relayout();
            }
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if self.shell.as_ref().is_none_or(|s| s.wl() != surface) {
            return; // of a window that is gone
        }
        self.waiting = false;
        if std::mem::take(&mut self.again) {
            self.draw();
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.hide();
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        c: WindowConfigure,
        _: u32,
    ) {
        if !matches!(&self.shell, Some(Shell::Full(w)) if w == window) {
            return;
        }
        let side = |v: Option<std::num::NonZeroU32>, now| v.map_or(now, |v| v.get() as i32);
        let size = (
            side(c.new_size.0, self.size.0),
            side(c.new_size.1, self.size.1),
        );
        let fills = c.is_maximized() || c.is_fullscreen();
        let same = self.ready && size == self.size && self.surface().maximized == fills;
        if same {
            window.commit(); // the answer it waits for
            return;
        }
        self.size = size;
        self.ready = true;
        self.surface().maximized = fills;
        self.relayout();
    }
}

impl LayerShellHandler for App {
    /// Its screen was unplugged.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if matches!(&self.shell, Some(Shell::Mini(l)) if l == layer) {
            self.hide();
            if !self.screens().is_empty() {
                self.show();
            }
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if !self.ready && matches!(&self.shell, Some(Shell::Mini(l)) if l == layer) {
            self.ready = true;
            self.relayout();
        }
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            if self.shell.as_ref().is_none_or(|s| *s.wl() != e.surface) {
                continue;
            }
            match e.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    if self.drag.is_some() {
                        self.drag_to(e.position);
                        continue;
                    }
                    self.set_cursor(e.position);
                    let edge = self.edge_at(e.position).is_some();
                    let over = self.button_at(e.position).filter(|_| !edge);
                    self.set_hover(over);
                    self.moved(e.position);
                }
                PointerEventKind::Axis { vertical, .. } => self.wheel(e.position, vertical),
                PointerEventKind::Leave { .. } => {
                    self.pointer_cell = None;
                    self.set_hover(None);
                }
                PointerEventKind::Press { button, serial, .. } if button == LEFT => {
                    self.on_press(e.position, serial);
                }
                // only for the screens: the title bar has no use for it
                PointerEventKind::Press { button, .. } if button == RIGHT => {
                    // the mini window is one whole thing
                    let mini = self.is_mini().then_some((0, 0));
                    if let Some((column, row)) = mini.or_else(|| self.cell_at(e.position)) {
                        self.send(Event::Mouse(MouseEvent {
                            kind: MouseEventKind::Down(MouseButton::Right),
                            column,
                            row,
                            modifiers: KeyModifiers::NONE,
                        }));
                    }
                }
                PointerEventKind::Release { button, .. } if button == LEFT => {
                    self.drop_mini();
                    let down = self.pressed.take();
                    if let Some(b) = down.filter(|_| down == self.button_at(e.position)) {
                        self.press(b);
                    }
                }
                _ => {}
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.send(Event::FocusGained);
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.send(Event::FocusLost);
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        e: KeyEvent,
    ) {
        self.on_key(&e);
    }

    /// Repeats come through the event loop (`new_capability`).
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        e: KeyEvent,
    ) {
        self.on_key(&e);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        mods: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.mods = mods;
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut App, _: &WlKeyboard, e: KeyEvent| app.on_key(&e));
            self.keyboard = self
                .seats
                .get_keyboard_with_repeat(qh, &seat, None, self.handle.clone(), repeat)
                .ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            self.pointer = self
                .seats
                .get_pointer_with_theme::<App, ()>(
                    qh,
                    &seat,
                    self.shm.wl_shm(),
                    surface,
                    ThemeSpec::default(),
                )
                .ok();
            self.seat = Some(seat);
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
        if capability == Capability::Pointer {
            self.pointer = None;
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl BackgroundEffectHandler for App {
    fn background_effect_state(&mut self) -> &mut BackgroundEffectState {
        &mut self.effects
    }

    fn update_capabilities(&mut self) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    sctk::registry_handlers![OutputState, SeatState];
}

sctk::delegate_registry!(App);
sctk::delegate_dispatch2!(App);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_and_corners_resize() {
        let at = |x: f64, y: f64| edge((x, y), (800.0, 600.0));
        assert_eq!(at(400.0, 300.0), None);
        assert_eq!(at(15.0, 15.0), None, "near a corner, but not on the edge");
        assert_eq!(at(2.0, 300.0), Some(ResizeEdge::Left));
        assert_eq!(at(799.0, 300.0), Some(ResizeEdge::Right));
        assert_eq!(at(400.0, 0.0), Some(ResizeEdge::Top));
        assert_eq!(at(400.0, 599.0), Some(ResizeEdge::Bottom));
        assert_eq!(at(10.0, 1.0), Some(ResizeEdge::TopLeft));
        assert_eq!(at(799.0, 590.0), Some(ResizeEdge::BottomRight));
    }

    #[test]
    fn a_wheel_step_may_come_in_parts() {
        let mut left = 0.0;
        let mut turn = |value120, absolute| {
            let v = AxisScroll {
                value120,
                absolute,
                ..AxisScroll::default()
            };
            wheel_steps(&mut left, v)
        };
        assert_eq!(turn(120, 15.0), 1, "a plain wheel");
        assert_eq!(turn(-240, -30.0), -2);
        let parts: Vec<i32> = (0..16).map(|_| turn(15, 1.9)).collect();
        assert_eq!(parts.iter().sum::<i32>(), 2, "{parts:?}");
        assert_eq!(parts[7], 1, "as soon as the step is whole");
        assert_eq!((turn(105, 13.0), turn(-15, -1.9)), (0, 0));
        assert_eq!(turn(-105, -13.0), -1, "back, from where it turned");
        assert_eq!((turn(0, 20.0), turn(0, 20.0)), (0, 1), "a touchpad");
    }

    #[test]
    fn the_mini_window_stays_on_a_screen() {
        let second = [2560, 0, 1440, 2560];
        assert!(holds(second, (2560, 0)) && !holds(second, (4000, 0)));
        assert_eq!(keep_in(second, (3900, -40), (290, 100)), [3710, 0]);
        assert_eq!(keep_in(second, (2600, 70), (290, 100)), [2600, 70]);
    }

    #[test]
    fn the_mini_window_is_round_with_an_edge() {
        let (w, h) = (80, 60);
        let mut px = vec![100u8; (w * h * 4) as usize];
        round(&mut px, w, h, 1);
        let alpha = |x: i32, y: i32| px[((y * w + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!((alpha(40, 0), alpha(0, 30), alpha(79, 30)), (255, 255, 255));
        assert_eq!((alpha(40, 30), alpha(15, 15)), (100, 100));
        assert_eq!((inset(30, h), inset(0, h) > 5), (0, true));
    }
}
