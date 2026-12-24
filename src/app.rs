//! Event loop, R7 owner, and the single worker thread that reads files.
//!
//! Rule (README): module data loading is always off-thread. The UI thread never
//! opens a file — it only drains `ModuleEvent`s.

use crate::data::bucket::Bucket;
use crate::data::clock::{Clock, SystemClock, local_tz};
use crate::data::csv::{self, Sample};
use crate::data::store::{LoadError, Store};
use crate::disk::run::{self as scans, Ask, Report};
use crate::hw::{self, Hardware, Request, Want, close};
use crate::modules::disk::{self, Disk};
use crate::modules::energy::calendar::{self, Calendar, Go, Span};
use crate::modules::energy::chart::{self, Chart};
use crate::modules::energy::live::{self, Live};
use crate::modules::energy::panel::Hit;
use crate::modules::energy::price_form::{self, PriceForm};
use crate::modules::home::{self, Facts, Home, Past};
use crate::modules::sensors::{self, Sensors};
use crate::modules::system::{self, System};
use crate::screen::{Clicks, Nav, Range, Screen, Tab};
use crate::tariff::{Price, Tariff};
use crate::theme::{Theme, dms};
use crate::ui::mini;
use crate::ui::wave::{Band, Bands};
use crate::visibility::{Seen, Visibility};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::widgets::Block;
use ratatui::{Frame, Terminal};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

/// How often the theme file is checked.
pub const TICK: Duration = Duration::from_millis(500);

/// The first frame waits this long for the worker's first read (normally a
/// few milliseconds), so the window opens with its numbers.
const FIRST_FRAME: Duration = Duration::from_millis(300);

/// `$AEGIS_FPS` (1–60) fixes the panel's frame rate; unset, the rate adapts
/// (see `Pacer`).
pub fn fps_env() -> Option<u32> {
    std::env::var("AEGIS_FPS")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map(|f| f.clamp(1, 60))
}

/// Paces the panel's wave so drawing it costs at most `BUDGET` of one core.
///
/// A frame's cost grows with the terminal's area (ratatui diffs and writes
/// every cell), so a fixed rate that is cheap at 100×30 costs several times
/// more at full screen. The pacer measures each frame and stretches the
/// interval to fit the budget, between `MAX_FPS` and `MIN_FPS`; below the
/// floor the motion would stutter, so the floor wins over the budget.
#[derive(Clone, Debug)]
pub struct Pacer {
    fixed: Option<Duration>,
    cost: Option<Duration>,
}

impl Pacer {
    pub const BUDGET: f64 = 0.008;
    pub const MAX_FPS: u32 = 20;
    pub const MIN_FPS: u32 = 12;

    /// `fixed`: `$AEGIS_FPS`, a rate the user chose and the pacer keeps.
    pub fn new(fixed: Option<u32>) -> Pacer {
        Pacer {
            fixed: fixed.map(|f| Duration::from_secs(1) / f),
            cost: None,
        }
    }

    /// Records what one frame took (averaged, so one slow frame does not
    /// halve the rate).
    pub fn record(&mut self, took: Duration) {
        self.cost = Some(match self.cost {
            None => took,
            Some(c) => c.mul_f64(0.8) + took.mul_f64(0.2),
        });
    }

    /// Time between frames.
    pub fn interval(&self) -> Duration {
        self.within((Self::MIN_FPS, Self::MAX_FPS))
    }

    /// The same between other rates, for what moves slowly.
    pub fn within(&self, (least, most): (u32, u32)) -> Duration {
        if let Some(f) = self.fixed {
            return f;
        }
        let fastest = Duration::from_secs(1) / most;
        let slowest = Duration::from_secs(1) / least;
        self.cost
            .map_or(fastest, |c| c.div_f64(Self::BUDGET))
            .clamp(fastest, slowest)
    }
}

/// Longest CSV tail the live panel keeps (`n` for `tail_rows`).
pub const TAIL: usize = 240;

/// R7 action set: what a screen did with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Used it; nothing to draw.
    None,
    Redraw,
    Quit,
    /// Not its key: the global keys get it.
    Ignored,
}

/// Everything a screen needs that is not its own state. A struct rather than a
/// growing argument list, so R7's `render(&self, frame, area)` stays honest as
/// more modules arrive.
pub struct FrameCtx<'a> {
    pub theme: &'a Theme,
    pub tariff: &'a Tariff,
    pub now: DateTime<Utc>,
    pub tz: Tz,
    /// Which contract rate the money on screen answers for (`p`).
    pub price: Price,
}

/// R7 module event set.
#[derive(Clone, Debug)]
pub enum ModuleEvent {
    Samples(Vec<Sample>),
    /// Once at start: the raw rows so far (≤ 2 days, R4), for today's peak and
    /// coverage, which the 20-minute tail cannot know.
    Backfill(Vec<Sample>),
    Buckets(Vec<Bucket>),
    /// The live source is unusable (absent, torn, permission).
    LoadFailed(String),
    /// `hourly.tsv` is corrupt: the TUI never repairs it, the fold does.
    HistoryUnavailable,
    /// One reading of the hardware, every `hw::EVERY` seconds.
    Hardware(Box<hw::Sample>),
    /// The apps and what each uses, after a reading, while they are asked
    /// for (`hw::Want::processes`).
    Processes(Vec<hw::apps::App>),
    /// What came of closing an app.
    Close(hw::apps::Key, hw::close::Outcome),
    /// From the disk's thread: the saved scans, or how a new one goes.
    Scan(Report),
}

/// What the event loop runs in: a terminal, or a window (`win`, `wayland`).
pub trait Host {
    /// Waits up to `timeout` for the next event.
    fn poll(&mut self, timeout: Duration) -> io::Result<Option<Event>>;
    /// Whether it is on a screen, focus or not.
    fn seen(&self) -> Seen;
    /// In the mini mode: a small window, always on top, with one view.
    fn mini(&self) -> bool {
        false
    }
    /// The current draw; `None` when there is no fresh sample.
    fn now(&mut self, _now: Option<Now>) {}
    /// `q`: true ends the event loop, as in a terminal; a window hides
    /// instead and keeps running.
    fn quit(&mut self) -> bool {
        true
    }
    /// Whether the screen wants pointer motion (Home's eye follows it). Only
    /// a window sends it, and only when it moves to another cell.
    fn want_motion(&mut self, _on: bool) {}
    /// Whether Home's eye wakes the first time it is seen: in a window, that
    /// starts once with the session, not in a terminal.
    fn wakes(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    pub watts: f64,
    pub band: Band,
}

struct Tty(Visibility);

impl Host for Tty {
    fn poll(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        Ok(if event::poll(timeout)? {
            Some(event::read()?)
        } else {
            None
        })
    }

    fn seen(&self) -> Seen {
        self.0.get()
    }
}

/// aegis in the terminal it was started from.
pub fn run(csv_path: PathBuf, data_dir: PathBuf, tariff: Tariff, bands: Bands) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let mouse = MouseGuard::on()?;
    let mut host = Tty(crate::visibility::watch());
    let res = run_in(&mut terminal, &mut host, csv_path, data_dir, tariff, bands);
    drop(mouse); // before restore, so the disable lands on the alt screen
    ratatui::restore();
    res
}

pub fn run_in<B: Backend<Error = io::Error>>(
    terminal: &mut Terminal<B>,
    host: &mut impl Host,
    csv_path: PathBuf,
    data_dir: PathBuf,
    tariff: Tariff,
    bands: Bands,
) -> io::Result<()> {
    let (tx, rx) = channel::<ModuleEvent>();
    let (kick_tx, kick_rx) = channel::<()>();
    let ask = hw::spawn(tx.clone());
    let close = close::spawn(tx.clone());
    let disk = scans::spawn(tx.clone(), data_dir.clone());
    let store = Store { dir: data_dir };
    std::thread::spawn(move || worker(csv_path, store, tx, kick_rx));

    let mut theme = Theme::load(dms::default_path());
    theme.start_fixed();
    let threads = Threads {
        kick: kick_tx,
        ask,
        close,
        disk,
    };
    let mut app = App::new(theme, tariff, bands, local_tz(), threads);
    app.tariff_file = crate::paths::tariff();
    app.system.context = close::Context::here();
    if host.wakes() {
        app.home.sleep();
    }
    event_loop(terminal, host, &mut app, rx)
}

/// Click-only mouse capture plus focus reports. `crossterm`'s
/// `EnableMouseCapture` also turns on motion tracking (1003), which would make
/// every pointer move a redraw. Focus reports (1004) let the app stop drawing
/// while its window is in the background; a terminal without them simply
/// never reports a loss of focus.
///
/// Windows delivers both as console events, not escape codes: focus always,
/// the mouse through crossterm. Motion comes along, and the event loop ignores
/// it without drawing.
struct MouseGuard;

impl MouseGuard {
    fn on() -> io::Result<MouseGuard> {
        let mut out = io::stdout();
        #[cfg(windows)]
        ratatui::crossterm::execute!(out, event::EnableMouseCapture)?;
        #[cfg(not(windows))]
        out.write_all(b"\x1b[?1000h\x1b[?1006h\x1b[?1004h")?;
        out.flush()?;
        Ok(MouseGuard)
    }
}

impl Drop for MouseGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        #[cfg(windows)]
        let _ = ratatui::crossterm::execute!(out, event::DisableMouseCapture);
        #[cfg(not(windows))]
        let _ = out.write_all(b"\x1b[?1004l\x1b[?1000l\x1b[?1006l");
        let _ = out.flush();
    }
}

/// The ways to the threads that work for the app.
pub struct Threads {
    /// Tells the one that reads the files to read now (`r`).
    pub kick: Sender<()>,
    /// Tells the hardware's what to read.
    pub ask: Sender<Request>,
    /// Closes an app (`hw::close`).
    pub close: Sender<close::Order>,
    /// Loads the scans of the disk, starts one or cancels it.
    pub disk: Sender<Ask>,
}

/// What the event loop keeps between events: the screens, where the user is,
/// and whether a draw is due. Apart from the loop so the order of the keys
/// can be tested without a terminal.
pub struct App {
    pub nav: Nav,
    pub live: Live,
    pub calendar: Calendar,
    pub chart: Chart,
    pub home: Home,
    pub sensors: Sensors,
    pub system: System,
    pub disk: Disk,
    pub hw: Hardware,
    pub theme: Theme,
    pub tariff: Tariff,
    /// Where the form writes it.
    pub tariff_file: PathBuf,
    /// The form for the price, when it is open (`e` on Energy).
    form: Option<PriceForm>,
    /// Which contract rate the money on screen answers for (`p`).
    pub price: Price,
    pub tz: Tz,
    /// A draw is due.
    pub dirty: bool,
    pub focused: bool,
    /// Out of sight and without focus: new data waits for it to be seen.
    hidden: bool,
    /// Only a mini view is on screen.
    mini: bool,
    clicks: Clicks,
    /// Where the last frame drew the tab bar.
    pub tabs: crate::ui::tabs::Hits,
    threads: Threads,
    /// What the hardware's thread was last told to read.
    want: Want,
    /// The animation clock's origin.
    clock: Instant,
}

impl App {
    pub fn new(theme: Theme, tariff: Tariff, bands: Bands, tz: Tz, threads: Threads) -> App {
        let mut live = Live::default();
        live.tz = tz;
        live.bands = bands;
        App {
            nav: Nav::new(),
            live,
            calendar: Calendar::default(),
            chart: Chart::default(),
            home: Home::default(),
            sensors: Sensors::default(),
            system: System::default(),
            disk: Disk::default(),
            hw: Hardware::default(),
            theme,
            tariff,
            tariff_file: PathBuf::new(),
            form: None,
            price: Price::default(),
            tz,
            dirty: true,
            focused: true,
            hidden: false,
            mini: false,
            clicks: Clicks::default(),
            tabs: Vec::new(),
            threads,
            want: Want::default(),
            clock: Instant::now(),
        }
    }

    /// Seconds on the animation clock.
    pub fn t(&self) -> f64 {
        self.clock.elapsed().as_secs_f64()
    }

    fn today(&self) -> NaiveDate {
        SystemClock.now().with_timezone(&self.tz).date_naive()
    }

    /// One event from the host; false when the loop must end. Any event that
    /// does something asks for a draw; one that does nothing (a key release)
    /// must not cancel a draw that was already due.
    pub fn on_event(&mut self, event: Event, host: &mut impl Host) -> bool {
        let screen = self.nav.current();
        let acts = match &event {
            Event::Key(k) => k.kind == KeyEventKind::Press,
            Event::Mouse(m) => matches!(
                m.kind,
                MouseEventKind::Down(_) | MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
            ),
            _ => false,
        };
        if acts && !self.mini && self.nav.tab() == Tab::Home {
            self.dirty |= self.home.rouse();
        }
        match event {
            Event::Key(k) if k.kind == KeyEventKind::Press => return self.on_key(k, host),
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.on_click(m.column, m.row);
            }
            // System's only: close the app under the pointer
            Event::Mouse(m)
                if m.kind == MouseEventKind::Down(MouseButton::Right)
                    && !self.mini
                    && self.nav.tab() == Tab::System =>
            {
                self.dirty |= self.system.on_right_click(m.column, m.row);
            }
            // The mini mode has no keys: the wheel turns its views, and
            // System's changes what it is about with the right button.
            Event::Mouse(m) if self.mini => match m.kind {
                MouseEventKind::ScrollDown => self.dirty |= self.nav.turn(true),
                MouseEventKind::ScrollUp => self.dirty |= self.nav.turn(false),
                MouseEventKind::Down(MouseButton::Right) if self.nav.mini() == Tab::System => {
                    self.system.next_lead();
                    self.dirty = true;
                }
                _ => {}
            },
            Event::Mouse(m) if self.nav.tab() == Tab::Home => {
                let t = self.t();
                match m.kind {
                    MouseEventKind::Moved => self.home.on_motion(m.column, m.row, t),
                    MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                        let down = m.kind == MouseEventKind::ScrollDown;
                        let go = self.home.on_wheel(down, t);
                        self.home_go(go);
                    }
                    _ => {}
                }
            }
            Event::Mouse(m) if self.nav.tab() == Tab::System => {
                let action = match m.kind {
                    MouseEventKind::ScrollDown => self.system.on_wheel(true),
                    MouseEventKind::ScrollUp => self.system.on_wheel(false),
                    _ => Action::None,
                };
                self.dirty |= action == Action::Redraw;
            }
            Event::Mouse(m) if self.nav.tab() == Tab::Disk => {
                let action = match m.kind {
                    MouseEventKind::ScrollDown => self.disk.on_wheel(true),
                    MouseEventKind::ScrollUp => self.disk.on_wheel(false),
                    _ => Action::None,
                };
                self.dirty |= action == Action::Redraw;
            }
            Event::Resize(_, _) => self.dirty = true,
            Event::FocusLost => {
                self.focused = false;
                self.dirty = true;
            }
            Event::FocusGained => {
                self.focused = true;
                self.dirty = true;
            }
            _ => {}
        }
        self.after(screen);
        true
    }

    /// The first layer that uses a key takes it: the screen (its dialog, then
    /// its text field, then the rest), then the globals (`0`–`4`, Esc,
    /// Backspace, `c`, `r`, `q`).
    fn on_key(&mut self, k: KeyEvent, host: &mut impl Host) -> bool {
        if let Some(form) = &mut self.form {
            let answer = form.on_key(k.code);
            self.priced(answer);
            return true;
        }
        let screen = self.nav.current();
        let action = match self.nav.tab() {
            Tab::Energy => self.energy_key(k),
            Tab::Home => {
                let go = self.home.on_key(k.code, self.t());
                self.home_go(go)
            }
            Tab::Sensors if self.sensors.on_key(k.code) => Action::Redraw,
            Tab::System => self.system_key(k),
            Tab::Disk => {
                let action = self.disk.on_key(k.code);
                self.scan_disk();
                action
            }
            _ => Action::Ignored,
        };
        let go_on = match action {
            Action::Ignored => self.global_key(k.code, host),
            Action::Quit => !host.quit(),
            Action::Redraw | Action::None => true,
        };
        if action == Action::Redraw {
            self.dirty = true;
        }
        self.after(screen);
        go_on
    }

    fn system_key(&mut self, k: KeyEvent) -> Action {
        let action = self.system.on_key(k);
        self.close_app();
        action
    }

    /// Sends what System's dialog just confirmed.
    fn close_app(&mut self) {
        if let Some(order) = self.system.order() {
            let _ = self.threads.close.send(order);
        }
    }

    /// Sends what Disk was told to start or to stop.
    fn scan_disk(&mut self) {
        if let Some(ask) = self.disk.order() {
            let _ = self.threads.disk.send(ask);
        }
    }

    /// Energy's keys; `Ignored` for any other.
    fn energy_key(&mut self, k: KeyEvent) -> Action {
        let today = self.today();
        let screen = self.nav.current();
        match k.code {
            KeyCode::Char('l') => {
                self.nav.home();
                return Action::Redraw;
            }
            KeyCode::Char('e') => {
                self.form = Some(PriceForm::new(&self.tariff));
                return Action::Redraw;
            }
            KeyCode::Char('p') => {
                if self.tariff.two_rates() {
                    self.price = match self.price {
                        Price::Subsistence => Price::Full,
                        Price::Full => Price::Subsistence,
                    };
                }
                return Action::Redraw;
            }
            _ => {}
        }
        // `t w m` are the calendar's and the chart's own keys there; from the
        // panel they open the calendar. `a` opens the whole record.
        match (screen, Range::from_key(k.code)) {
            (Screen::Live | Screen::Calendar, Some(Range::All)) => {
                self.chart.money = self.calendar.money;
                self.chart.open(None, today);
                self.nav.open(Screen::Chart);
                self.chart.back = self.back_from_chart();
                return Action::Redraw;
            }
            (Screen::Live, Some(r)) => {
                if let Some(span) = Span::from_range(r) {
                    self.calendar.open(span, today);
                    self.nav.open(Screen::Calendar);
                }
                return Action::Redraw;
            }
            _ => {}
        }
        match screen {
            Screen::Live => self.live.on_key(k),
            Screen::Calendar => {
                if !calendar::uses(k.code) {
                    return Action::Ignored;
                }
                if self.calendar.on_key(k.code, today) == Go::Chart {
                    self.open_chart(today);
                }
                Action::Redraw
            }
            Screen::Chart => {
                if !chart::uses(k.code) {
                    return Action::Ignored;
                }
                self.chart.on_key(k.code, today);
                Action::Redraw
            }
        }
    }

    fn open_chart(&mut self, today: NaiveDate) {
        let day = self.calendar.anchor(today);
        self.chart.money = self.calendar.money;
        self.chart.open(Some(self.calendar.span()), day);
        self.nav.open(Screen::Chart);
        self.chart.back = self.back_from_chart();
    }

    /// The level under the chart, named for its bottom line.
    fn back_from_chart(&self) -> &'static str {
        match self.nav.path() {
            [.., Screen::Calendar, Screen::Chart] => "calendario",
            _ => "panel",
        }
    }

    /// The keys every screen shares. False when the loop must end.
    fn global_key(&mut self, code: KeyCode, host: &mut impl Host) -> bool {
        if let Some(tab) = Tab::from_key(code) {
            self.dirty |= self.nav.go(tab);
            return true;
        }
        match code {
            KeyCode::Esc | KeyCode::Backspace => {
                self.dirty |= self.nav.back();
            }
            KeyCode::Char('c') => {
                self.theme.toggle();
                self.dirty = true;
            }
            KeyCode::Char('r') => {
                let _ = self.threads.kick.send(()); // the worker reads now
                let _ = self.threads.ask.send(Request::Refresh);
                if self.nav.tab() == Tab::Disk {
                    let _ = self.threads.disk.send(Ask::Load);
                }
            }
            KeyCode::Char('q') => return !host.quit(),
            _ => {}
        }
        true
    }

    /// What Home asked for.
    fn home_go(&mut self, go: home::Go) -> Action {
        match go {
            home::Go::Ignored => Action::Ignored,
            home::Go::None => Action::None,
            home::Go::Redraw => {
                self.dirty = true;
                Action::Redraw
            }
            home::Go::Open(tab) => {
                self.dirty |= self.nav.go(tab);
                Action::Redraw
            }
        }
    }

    /// What the form answered.
    fn priced(&mut self, answer: price_form::Answer) {
        self.dirty = true;
        match answer {
            price_form::Answer::Open => {}
            price_form::Answer::Cancel => self.form = None,
            price_form::Answer::Save => {
                let Some(form) = &mut self.form else { return };
                let Ok(prices) = form.prices() else { return };
                match Tariff::save(&self.tariff_file, form.currency(), prices) {
                    Ok(()) => {
                        self.tariff = Tariff::load(&self.tariff_file);
                        self.form = None;
                    }
                    Err(e) => form.failed = Some(format!("no se guardó: {e}")),
                }
            }
        }
    }

    fn on_click(&mut self, col: u16, row: u16) {
        let today = self.today();
        let double = self.clicks.press(Instant::now(), col, row);
        let at = ratatui::layout::Position::new(col, row);
        // the dialogs are over everything, the tabs too
        if let Some(form) = &mut self.form {
            let answer = form.on_click(col, row);
            self.priced(answer);
            return;
        }
        if self.system.asking() {
            self.system.on_click(col, row, double);
            self.close_app();
            self.dirty = true;
            return;
        }
        if let Some(&(_, tab)) = self.tabs.iter().find(|(r, _)| r.contains(at)) {
            // the only way out of System while its search takes the keys
            self.system.leave();
            self.dirty |= self.nav.go(tab);
            return;
        }
        match self.nav.tab() {
            Tab::Home => {
                let go = self.home.on_click(col, row, self.t());
                self.home_go(go);
                return;
            }
            Tab::Sensors => {
                self.dirty |= self.sensors.on_click(col, row);
                return;
            }
            Tab::System => {
                self.dirty |= self.system.on_click(col, row, double);
                return;
            }
            Tab::Disk => {
                self.dirty |= self.disk.on_click(col, row, double);
                self.scan_disk();
                return;
            }
            Tab::Energy => {}
        }
        self.dirty = true;
        match self.nav.current() {
            Screen::Chart => {
                self.chart.on_click(col, row, today);
            }
            Screen::Calendar => {
                if self.calendar.on_click(col, row, double, today) == Go::Chart {
                    self.open_chart(today);
                }
            }
            Screen::Live => match self.live.on_click(col, row) {
                Some(Hit::Open(range)) => {
                    if let Some(span) = Span::from_range(range) {
                        self.calendar.open(span, today);
                        self.nav.open(Screen::Calendar);
                    }
                }
                Some(Hit::Price) => self.form = Some(PriceForm::new(&self.tariff)),
                None => {}
            },
        }
    }

    /// Going back finds the calendar where the chart was left.
    fn after(&mut self, was: Screen) {
        if was == Screen::Chart && self.nav.tab() == Tab::Energy {
            let today = self.today();
            self.calendar.money = self.chart.money;
            if let Some(span) = self.chart.scope() {
                self.calendar.open(span, self.chart.anchor(today));
            }
        }
    }

    /// Where the host says it is. Hidden, nothing is drawn for new data: a
    /// pending draw would keep the loop from waiting. Seen again, it draws
    /// once, focus or not. `Seen::Unknown` (tmux, ssh) draws as always.
    pub fn seen(&mut self, seen: Seen) {
        let hidden = !self.focused && seen == Seen::Hidden;
        if self.hidden && !hidden {
            self.dirty = true;
        }
        if hidden {
            self.system.cancel();
        }
        self.hidden = hidden;
    }

    /// Tells the hardware thread what the screen needs, when that changes, and
    /// the disk's to load when Disk is on it. Call it after `seen`.
    pub fn ask(&mut self, mini: bool) {
        self.mini = mini;
        if mini {
            self.system.cancel();
        }
        let want = match self.on_screen() {
            _ if self.hidden => Want::default(),
            Tab::System => self.system.want(),
            tab => Want {
                detail: tab == Tab::Sensors,
                ..Want::default()
            },
        };
        if want != self.want {
            if self.want.processes && !want.processes {
                self.system.forget();
            }
            self.want = want;
            let _ = self.threads.ask.send(Request::Want(want));
        }
        let (shown, t) = (self.disk_shown(), self.t());
        let home = !self.hidden && self.on_screen() == Tab::Home;
        if self.disk.due(shown, t) || home && self.disk.due_at_home() {
            let _ = self.threads.disk.send(Ask::Load);
        }
    }

    /// The tab on screen; in the mini mode, the one whose view it shows.
    fn on_screen(&self) -> Tab {
        if self.mini {
            self.nav.mini()
        } else {
            self.nav.tab()
        }
    }

    /// The screen is missing something it just asked for.
    fn expecting(&self) -> bool {
        let no_detail = || self.hw.last.as_ref().is_some_and(|s| s.cores.is_empty());
        self.want.detail && no_detail()
            || self.want.processes && self.system.waiting()
            || self.disk_shown() && self.disk.waiting()
    }

    fn disk_shown(&self) -> bool {
        !self.hidden && self.on_screen() == Tab::Disk
    }

    /// Whether the passing of time alone changed the screen: the panel counts
    /// a sample's seconds, and a reading that stops coming grows old. The
    /// mini panel counts nothing.
    fn aged(&self, now: i64) -> bool {
        match self.on_screen() {
            Tab::Energy => !self.mini && self.nav.current() == Screen::Live,
            Tab::Home => self.home.outdated(&self.facts(now)),
            Tab::Sensors | Tab::System | Tab::Disk => self.hw.stale(now).is_some(),
        }
    }

    /// What Home shows of each destination.
    fn facts(&self, now: i64) -> Facts {
        let hw = self.hw.fresh(now);
        Facts {
            now: self.live.now(now),
            cpu: hw.and_then(|s| s.cpu.load),
            gpu: hw.and_then(|s| s.gpu.edge),
            disk: hw.and_then(|s| s.space).and_then(disk::used_percent),
            past: Past::read(&self.live, &self.hw, &self.disk, now),
        }
    }

    /// One frame of the current screen. `mini`: only its mini view.
    pub fn draw(&mut self, f: &mut Frame, now: DateTime<Utc>, mini: bool) {
        let screen = self.nav.current();
        let home = self.nav.tab() == Tab::Home;
        let sensors = self.nav.tab() == Tab::Sensors;
        let system = self.nav.tab() == Tab::System;
        let disk = self.nav.tab() == Tab::Disk;
        let area = f.area();
        // Every screen but Home and the mini panel has the tab bar, one row
        // more than the screen itself needs.
        let bar = u16::from(!mini && !home);
        // A terminal-level refusal, so no screen can skip it (the panel has
        // its own smaller layouts).
        let min = match screen {
            _ if mini => (0, 0),
            _ if home => (home::MIN_W, home::MIN_H),
            _ if sensors => (sensors::MIN_W, sensors::MIN_H + bar),
            _ if system => (system::MIN_W, system::MIN_H + bar),
            _ if disk => (disk::MIN_W, disk::MIN_H + bar),
            Screen::Live => (live::MIN_W, live::MIN_H + bar),
            Screen::Calendar => (calendar::MIN_W, calendar::MIN_H + bar),
            Screen::Chart => (chart::MIN_W, chart::MIN_H + bar),
        };
        self.tabs.clear();
        let theme = &self.theme;
        if area.width < min.0 || area.height < min.1 {
            crate::modules::refuse(f, area, theme, min);
            self.system.cancel();
            self.form = None;
            return;
        }
        f.render_widget(Block::default().style(crate::modules::screen(theme)), area);
        let ctx = FrameCtx {
            theme,
            tariff: &self.tariff,
            now,
            tz: self.tz,
            price: self.price,
        };
        // the window paints it by itself (`ui::mini`)
        let sketch = mini.then(|| match self.nav.mini() {
            Tab::Sensors => self.sensors.mini(&ctx, &self.hw),
            Tab::System => self.system.mini(&ctx, &self.hw),
            Tab::Disk => self.disk.mini(&ctx, &self.hw),
            _ => self.live.mini(&ctx),
        });
        mini::show(sketch);
        let inner = Rect {
            y: area.y + bar,
            height: area.height - bar,
            ..area
        };
        match screen {
            _ if mini => {}
            _ if home => {
                let facts = self.facts(now.timestamp());
                self.home.render(f, area, &ctx, &facts);
            }
            _ if sensors => self.sensors.render(f, inner, &ctx, &self.hw, &self.live),
            _ if system => self.system.render(f, inner, &ctx, &self.hw),
            _ if disk => self.disk.render(f, inner, &ctx, &self.hw),
            Screen::Live => self.live.render(f, inner, &ctx),
            Screen::Calendar => self.calendar.render(f, inner, &ctx),
            Screen::Chart => self.chart.render(f, inner, &ctx),
        }
        if bar == 1 {
            crate::ui::tabs::raise(f.buffer_mut(), area);
            self.tabs = crate::ui::tabs::draw(f.buffer_mut(), area, &self.nav, theme.roles());
        }
        if !mini
            && let Some(form) = &self.form
            && !form.draw(f.buffer_mut(), area, theme.roles())
        {
            self.form = None; // no key is for what cannot be seen
        }
    }

    /// Hand a worker event to the screens that use it.
    pub fn feed(&mut self, ev: ModuleEvent) {
        if let ModuleEvent::Hardware(s) = ev {
            let now = s.t;
            let space = self.hw.last.as_ref().and_then(|s| s.space);
            let moved = s.space != space;
            self.hw.apply(*s);
            let shown = match self.on_screen() {
                Tab::Sensors => true,
                Tab::Disk => moved,
                Tab::Home => self.home.outdated(&self.facts(now)),
                // System draws once, with the apps that come right after
                _ => false,
            };
            self.dirty |= shown && !self.hidden;
            return;
        }
        if let ModuleEvent::Processes(apps) = ev {
            // one that was on its way when the screen changed is not wanted
            if self.want.processes {
                self.system.apply(apps);
                self.dirty |= !self.hidden;
            }
            return;
        }
        if let ModuleEvent::Close(app, outcome) = ev {
            self.system.closed(&app, outcome);
            if self.want.processes {
                let _ = self.threads.ask.send(Request::Refresh); // its row is gone, or not
                self.dirty |= !self.hidden;
            }
            return;
        }
        if let ModuleEvent::Scan(report) = ev {
            self.dirty |= self.disk.apply(report) && self.disk_shown();
            return;
        }
        let screen = self.nav.current();
        let energy = self.nav.tab() == Tab::Energy;
        let mut changed = false;
        if is_history(&ev) {
            changed |= self.chart.apply(ev.clone()) && energy && screen == Screen::Chart;
            changed |= self.calendar.apply(ev.clone()) && energy && screen == Screen::Calendar;
        }
        changed |= self.live.apply(ev);
        self.dirty |= changed && !self.hidden;
    }
}

/// Draws only when something on screen changed: a key, a resize, focus, new
/// data, the theme, the sample age's second, or a frame of
/// the panel's wave (paced by `Pacer`). It animates while it can be seen:
/// focused, or (under niri) on a workspace some monitor shows, focus or not
/// (`visibility`). Out of sight nothing animates and it draws only for new
/// data.
fn event_loop<B: Backend<Error = io::Error>>(
    terminal: &mut Terminal<B>,
    host: &mut impl Host,
    app: &mut App,
    rx: Receiver<ModuleEvent>,
) -> io::Result<()> {
    let mut pacer = Pacer::new(fps_env());
    let deadline = Instant::now() + FIRST_FRAME;
    while let Ok(ev) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        // The history is the last thing the worker's first round sends.
        let last = is_history(&ev);
        app.feed(ev);
        if last {
            break;
        }
    }

    let cat_frame = Duration::from_secs(1) / crate::ui::cat::FPS;
    let chart_frame = Duration::from_secs(1) / chart::FPS;

    let mut last_frame = Instant::now() - Duration::from_secs(1);
    let mut last_theme = Instant::now();
    let mut drawn_second = 0i64;
    let mut motion = false;
    // An event polled while draining the pointer's moves.
    let mut stash: Option<Event> = None;

    // Time until whatever moves on the screen needs its next frame, if
    // anything does. The mini mode stays up during games, so it only draws
    // new data.
    macro_rules! wait {
        ($shown:expr) => {{
            let since = last_frame.elapsed();
            let gap = |f: Duration| f.saturating_sub(since);
            match (app.nav.tab(), app.nav.current()) {
                _ if !$shown || host.mini() => None,
                // focus alone is not being seen: a window starts hidden
                (Tab::Home, _) if app.home.asleep() && host.seen() == Seen::Hidden => None,
                (Tab::Home, _) => app.home.wait(app.t()).map(|s| match app.home.waking_up() {
                    true => Duration::from_secs_f64(s),
                    false => Duration::from_secs_f64(s).max(gap(pacer.interval())),
                }),
                (Tab::Disk, _) => app.disk.frames().map(|s| gap(Duration::from_secs_f64(s))),
                (Tab::Sensors, _) => app
                    .sensors
                    .moves(&app.hw, SystemClock.now().timestamp())
                    .then(|| gap(pacer.within(sensors::FRAMES))),
                (Tab::System, _) => app.system.frames().map(|s| gap(Duration::from_secs_f64(s))),
                (Tab::Energy, Screen::Live) => Some(gap(pacer.interval())),
                (Tab::Energy, Screen::Calendar) => app.calendar.animated().then(|| gap(cat_frame)),
                (Tab::Energy, Screen::Chart) => app.chart.animated().then(|| gap(chart_frame)),
            }
        }};
    }

    loop {
        // Animate while someone can see it: focused, or on a shown workspace.
        let shown = app.focused || host.seen() == Seen::Visible;
        let timeout = match wait!(shown) {
            _ if app.dirty => Duration::ZERO, // a draw is due: the first one, or after Esc
            Some(w) => w,
            None if app.expecting() => Duration::from_millis(100),
            // as often as the scan says how it goes
            None if app.disk.scanning() && app.disk_shown() => Duration::from_millis(250),
            None => Duration::from_secs(1), // only to drain the workers
        };
        let polled = match stash.take() {
            Some(e) => Some(e),
            None => host.poll(timeout)?,
        };
        if let Some(mut event) = polled {
            // Only the last of the pointer's queued moves matters.
            while is_motion(&event) {
                match host.poll(Duration::ZERO)? {
                    Some(next) if is_motion(&next) => event = next,
                    next => {
                        stash = next;
                        break;
                    }
                }
            }
            // Back to a size it had before, ratatui would keep what it drew.
            if matches!(event, Event::Resize(_, _)) {
                terminal.clear()?;
            }
            if !app.on_event(event, host) {
                return Ok(());
            }
        }
        let screen = app.nav.current(); // a key may have moved it
        let tab = app.nav.tab();
        let seen = host.seen();
        let shown = app.focused || seen == Seen::Visible;
        app.seen(seen);
        app.ask(host.mini());
        let want = tab == Tab::Home && !host.mini();
        if want != motion {
            motion = want;
            host.want_motion(want);
        }

        if last_theme.elapsed() >= TICK {
            last_theme = Instant::now();
            // read now, drawn when seen
            if app.theme.refresh() && !app.hidden {
                app.dirty = true;
            }
        }
        while let Ok(ev) = rx.try_recv() {
            app.feed(ev);
        }
        host.now(app.live.now(SystemClock.now().timestamp()));
        // Only what someone can see moves.
        if wait!(shown).is_some_and(|w| w.is_zero()) {
            last_frame = Instant::now();
            let t = app.t();
            match (tab, screen) {
                // the eye asks for a frame only when it moved
                (Tab::Home, _) => app.dirty |= app.home.animate(t),
                (Tab::Disk, _) => app.disk.animate(t),
                (Tab::Sensors, _) => {
                    let now = SystemClock.now().timestamp();
                    app.sensors.animate(t, &app.hw, now);
                }
                (Tab::System, _) => app.system.animate(t),
                (_, Screen::Live) => app.live.animate(t),
                (_, Screen::Calendar) => app.calendar.animate(t),
                (_, Screen::Chart) => app.chart.animate(t),
            }
            app.dirty |= tab != Tab::Home;
        }
        let now = SystemClock.now();
        let panel = tab == Tab::Energy && screen == Screen::Live;
        let second = now.timestamp();
        if shown && second != drawn_second && app.aged(second) {
            app.dirty = true;
        }
        if !app.dirty {
            continue;
        }
        app.dirty = false;
        drawn_second = now.timestamp();

        let started = Instant::now();
        let mini = host.mini();
        terminal.draw(|f| app.draw(f, now, mini))?;
        if panel || matches!(tab, Tab::Home | Tab::Sensors) {
            pacer.record(started.elapsed());
        }
    }
}

fn is_motion(e: &Event) -> bool {
    matches!(e, Event::Mouse(m) if m.kind == MouseEventKind::Moved)
}

fn is_history(ev: &ModuleEvent) -> bool {
    matches!(
        ev,
        ModuleEvent::Buckets(_) | ModuleEvent::HistoryUnavailable
    )
}

/// One thread, one job: keep the UI's snapshots fresh.
///
/// CUJ 4: a read that comes back empty is retried once after 200 ms before the
/// panel is allowed to say anything, so a mid-rewrite file is not "no data".
fn worker(csv_path: PathBuf, store: Store, tx: Sender<ModuleEvent>, kick: Receiver<()>) {
    let mut first = true;
    let mut backfill = true;
    let mut hourly_mtime: Option<SystemTime> = None;
    loop {
        if !first {
            let _ = kick.recv_timeout(Duration::from_secs(1));
        }
        let mut ev = read_once(&csv_path);
        if first {
            if matches!(&ev, ModuleEvent::Samples(s) if s.is_empty()) {
                std::thread::sleep(Duration::from_millis(200));
                ev = read_once(&csv_path);
            }
            first = false;
        }
        if tx.send(ev).is_err() {
            return; // the TUI is gone
        }
        if backfill {
            // Once: today's peak and coverage need the rows before the tail.
            backfill = false;
            if tx
                .send(ModuleEvent::Backfill(csv::rows_all(&csv_path)))
                .is_err()
            {
                return;
            }
        }

        // Derived data changes once per fold; reload only when it moved.
        let mt = std::fs::metadata(store.hourly_path())
            .and_then(|m| m.modified())
            .ok();
        if mt.is_some() && mt != hourly_mtime {
            let loaded = store.load_hourly();
            if matches!(loaded, Err(LoadError::Io(_))) {
                continue; // busy: what is on screen stays, and we try again
            }
            hourly_mtime = mt;
            let ev = match loaded {
                Ok(b) => ModuleEvent::Buckets(b),
                Err(_) => ModuleEvent::HistoryUnavailable,
            };
            if tx.send(ev).is_err() {
                return;
            }
        }
    }
}

fn read_once(path: &PathBuf) -> ModuleEvent {
    match std::fs::metadata(path) {
        Err(_) => ModuleEvent::LoadFailed(live::NO_SOURCE.to_string()),
        Ok(m) if m.len() == 0 => ModuleEvent::Samples(Vec::new()),
        Ok(_) => ModuleEvent::Samples(csv::tail_rows(path, TAIL)),
    }
}
