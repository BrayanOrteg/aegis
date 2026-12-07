//! Event loop, R7 owner, and the single worker thread that reads files.
//!
//! Rule (README): module data loading is always off-thread. The UI thread never
//! opens a file — it only drains `ModuleEvent`s.

use crate::data::bucket::Bucket;
use crate::data::clock::{Clock, SystemClock, local_tz};
use crate::data::csv::{self, Sample};
use crate::data::store::{LoadError, Store};
use crate::modules::energy::calendar::{self, Calendar, Go, Span};
use crate::modules::energy::chart::{self, Chart};
use crate::modules::energy::live::{self, Live};
use crate::screen::{Clicks, Nav, Range, Screen};
use crate::tariff::{Price, Tariff};
use crate::theme::{Mode, Theme, dms};
use crate::ui::wave::{Band, Bands};
use crate::view::{self, View};
use crate::visibility::{Seen, Visibility};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::widgets::Block;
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
        if let Some(f) = self.fixed {
            return f;
        }
        let fastest = Duration::from_secs(1) / Self::MAX_FPS;
        let slowest = Duration::from_secs(1) / Self::MIN_FPS;
        self.cost
            .map_or(fastest, |c| c.div_f64(Self::BUDGET))
            .clamp(fastest, slowest)
    }
}

/// Longest CSV tail the live panel keeps (`n` for `tail_rows`).
pub const TAIL: usize = 240;

/// R7 action set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Redraw,
    Quit,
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
}

/// What the event loop runs in: a terminal, or the window of `win`.
pub trait Host {
    /// Waits up to `timeout` for the next event.
    fn poll(&mut self, timeout: Duration) -> io::Result<Option<Event>>;
    /// Whether it is on a screen, focus or not.
    fn seen(&self) -> Seen;
    /// Showing only the mini panel.
    fn mini(&self) -> bool {
        false
    }
    /// The file that keeps the view while it is hidden (see `view`).
    fn view_file(&self) -> Option<PathBuf> {
        None
    }
    /// The current draw; `None` when there is no fresh sample.
    fn now(&mut self, _now: Option<Now>) {}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    pub watts: f64,
    pub band: Band,
}

struct Tty {
    visible: Visibility,
    view_file: Option<PathBuf>,
}

impl Host for Tty {
    fn poll(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        Ok(if event::poll(timeout)? {
            Some(event::read()?)
        } else {
            None
        })
    }

    fn seen(&self) -> Seen {
        self.visible.get()
    }

    fn view_file(&self) -> Option<PathBuf> {
        self.view_file.clone()
    }
}

/// aegis in the terminal it was started from. `resume`: the file that keeps
/// the view of the floating window while it is hidden (see `view`).
pub fn run(
    csv_path: PathBuf,
    data_dir: PathBuf,
    tariff: Tariff,
    bands: Bands,
    resume: Option<PathBuf>,
) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let mouse = MouseGuard::on()?;
    let mut host = Tty {
        visible: crate::visibility::watch(),
        view_file: resume,
    };
    let res = run_in(&mut terminal, &mut host, csv_path, data_dir, tariff, bands);
    drop(mouse); // before restore, so the disable lands on the alt screen
    ratatui::restore();
    if let (Ok(()), Some(file)) = (&res, &host.view_file) {
        let _ = std::fs::remove_file(file); // quit, not hidden: start over
    }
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
    let store = Store { dir: data_dir };
    std::thread::spawn(move || worker(csv_path, store, tx, kick_rx));

    let mut theme = Theme::load(dms::default_path());
    theme.start_fixed();
    event_loop(terminal, host, &mut theme, &tariff, bands, rx, kick_tx)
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

/// Draws only when something on screen changed: a key, a resize, focus, new
/// data, the theme, the sample age's second, or a frame of
/// the panel's wave (paced by `Pacer`). It animates while it can be seen:
/// focused, or (under niri) on a workspace some monitor shows, focus or not
/// (`visibility`). Out of sight nothing animates and it draws only for new
/// data.
fn event_loop<B: Backend<Error = io::Error>>(
    terminal: &mut Terminal<B>,
    host: &mut impl Host,
    theme: &mut Theme,
    tariff: &Tariff,
    bands: Bands,
    rx: Receiver<ModuleEvent>,
    kick: Sender<()>,
) -> io::Result<()> {
    let tz = local_tz();
    let mut live = Live::default();
    live.tz = tz;
    live.bands = bands;
    let mut chart = Chart::default();
    let mut calendar = Calendar::default();
    let mut clicks = Clicks::default();
    let mut nav = Nav::new(Screen::Live);
    let mut price = Price::default();
    let mut pacer = Pacer::new(fps_env());

    let mut since = unix_now();
    let resume = host.view_file();
    let mut saved = resume.as_deref().and_then(view::load);
    if let Some(v) = saved.clone() {
        nav = v.nav;
        calendar.open(v.span, v.day);
        calendar.money = v.money;
        chart.resume(v.scope, v.chart_day, v.cursor);
        chart.money = v.money;
        price = v.price;
        if v.dynamic {
            theme.toggle();
        }
        since = v.since.min(since);
    }
    let before = (unix_now() - since).max(0.0);
    live.animate(before);
    calendar.animate(before);

    let deadline = Instant::now() + FIRST_FRAME;
    while let Ok(ev) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        // The history is the last thing the worker's first round sends.
        let last = is_history(&ev);
        feed(ev, &mut live, &mut calendar, &mut chart, nav.current());
        if last {
            break;
        }
    }

    let cat_frame = Duration::from_secs(1) / crate::ui::cat::FPS;
    let chart_frame = Duration::from_secs(1) / chart::FPS;

    let mut dirty = true;
    let mut focused = true;
    let clock = Instant::now();
    let mut last_frame = Instant::now() - Duration::from_secs(1);
    let mut last_theme = Instant::now();
    let mut drawn_second = 0i64;

    // Time between frames of whatever moves on a screen, if anything does.
    // The mini panel stays up during games, so it only draws new data.
    macro_rules! frame_gap {
        ($screen:expr, $shown:expr) => {
            match $screen {
                _ if !$shown || host.mini() => None,
                Screen::Live => Some(pacer.interval()),
                Screen::Calendar => calendar.animated().then_some(cat_frame),
                Screen::Chart => chart.animated().then_some(chart_frame),
            }
        };
    }

    loop {
        let screen = nav.current();
        // Animate while someone can see it: focused, or on a shown workspace.
        let shown = focused || host.seen() == Seen::Visible;
        let frame = frame_gap!(screen, shown);
        let timeout = match frame {
            _ if dirty => Duration::ZERO, // a draw is due: the first one, or after Esc
            Some(f) => f.saturating_sub(last_frame.elapsed()),
            None => Duration::from_secs(1), // only to drain the worker
        };
        if let Some(event) = host.poll(timeout)? {
            // Any handled event redraws; an ignored one (a key release) must
            // not cancel a redraw that was already due.
            let mut handled = true;
            let today = SystemClock.now().with_timezone(&tz).date_naive();
            match event {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    if k.code == KeyCode::Char('q') {
                        return Ok(());
                    }
                    // One level up; at the root Esc does nothing (only q quits).
                    if matches!(k.code, KeyCode::Esc | KeyCode::Backspace) {
                        nav.back();
                        dirty = true;
                        continue;
                    }
                    let action = match screen {
                        Screen::Live => live.on_key(k),
                        Screen::Calendar => match calendar.on_key(k.code, today) {
                            Go::Chart => {
                                let day = calendar.anchor(today);
                                chart.money = calendar.money;
                                chart.open(Some(calendar.span()), day);
                                nav.open(Screen::Chart);
                                Action::Redraw
                            }
                            Go::Redraw => Action::Redraw,
                            Go::None => Action::None,
                        },
                        Screen::Chart => {
                            chart.on_key(k.code, today);
                            Action::None
                        }
                    };
                    if action == Action::Quit {
                        return Ok(());
                    }
                    // `t w m` are the calendar's and the chart's own keys
                    // there; from the panel they open the calendar.
                    match (screen, Range::from_key(k.code)) {
                        (Screen::Live | Screen::Calendar, Some(Range::All)) => {
                            chart.money = calendar.money;
                            chart.open(None, today);
                            nav.open(Screen::Chart);
                        }
                        (Screen::Live, Some(r)) => {
                            if let Some(span) = Span::from_range(r) {
                                calendar.open(span, today);
                                nav.open(Screen::Calendar);
                            }
                        }
                        _ => {}
                    }
                    match k.code {
                        KeyCode::Char('c') => theme.toggle(),
                        KeyCode::Char('r') => {
                            let _ = kick.send(()); // worker re-reads now
                        }
                        KeyCode::Char('l') => nav.home(),
                        KeyCode::Char('p') if tariff.two_rates() => {
                            price = match price {
                                Price::Subsistence => Price::Full,
                                Price::Full => Price::Subsistence,
                            };
                        }
                        _ => {}
                    }
                }
                Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                    let double = clicks.press(Instant::now(), m.column, m.row);
                    match screen {
                        Screen::Chart => {
                            chart.on_click(m.column, m.row, today);
                        }
                        Screen::Calendar => {
                            if calendar.on_click(m.column, m.row, double, today) == Go::Chart {
                                chart.money = calendar.money;
                                chart.open(Some(calendar.span()), calendar.anchor(today));
                                nav.open(Screen::Chart);
                            }
                        }
                        Screen::Live => {
                            if let Some(span) =
                                live.on_click(m.column, m.row).and_then(Span::from_range)
                            {
                                calendar.open(span, today);
                                nav.open(Screen::Calendar);
                            }
                        }
                    }
                }
                // Back to a size it had before, ratatui would keep what it drew.
                Event::Resize(_, _) => terminal.clear()?,
                Event::FocusLost => focused = false,
                Event::FocusGained => focused = true,
                _ => handled = false,
            }
            dirty |= handled;
            // Going back finds the calendar where the chart was left.
            if screen == Screen::Chart {
                calendar.money = chart.money;
                if let Some(span) = chart.scope() {
                    calendar.open(span, chart.anchor(today));
                }
            }
        }
        let screen = nav.current(); // a key may have moved it
        let shown = focused || host.seen() == Seen::Visible;

        if last_theme.elapsed() >= TICK {
            last_theme = Instant::now();
            dirty |= theme.refresh();
        }
        while let Ok(ev) = rx.try_recv() {
            dirty |= feed(ev, &mut live, &mut calendar, &mut chart, screen);
        }
        host.now(live.now(SystemClock.now().timestamp()));
        // Only what someone can see moves.
        let frame = frame_gap!(screen, shown);
        if frame.is_some_and(|f| last_frame.elapsed() >= f) {
            last_frame = Instant::now();
            let t = before + clock.elapsed().as_secs_f64();
            match screen {
                Screen::Live => live.animate(t),
                Screen::Calendar => calendar.animate(t),
                Screen::Chart => chart.animate(t),
            }
            dirty = true;
        }
        let now = SystemClock.now();
        if shown && !host.mini() && screen == Screen::Live && now.timestamp() != drawn_second {
            dirty = true;
        }
        if !dirty {
            continue;
        }
        dirty = false;
        drawn_second = now.timestamp();

        let started = Instant::now();
        let mini = host.mini();
        terminal.draw(|f| {
            let area = f.area();
            // A terminal-level refusal, so no screen can skip it (the panel
            // has its own smaller layouts).
            let min = match screen {
                _ if mini => (0, 0),
                Screen::Live => (live::MIN_W, live::MIN_H),
                Screen::Calendar => (calendar::MIN_W, calendar::MIN_H),
                Screen::Chart => (chart::MIN_W, chart::MIN_H),
            };
            if area.width < min.0 || area.height < min.1 {
                crate::modules::refuse(f, area, theme, min);
                return;
            }
            f.render_widget(Block::default().style(crate::modules::screen(theme)), area);
            let ctx = FrameCtx {
                theme,
                tariff,
                now,
                tz,
                price,
            };
            match screen {
                _ if mini => live.render_mini(f, area, &ctx),
                Screen::Live => live.render(f, area, &ctx),
                Screen::Calendar => calendar.render(f, area, &ctx),
                Screen::Chart => chart.render(f, area, &ctx),
            }
        })?;
        if screen == Screen::Live {
            pacer.record(started.elapsed());
        }

        if let Some(file) = &resume {
            let today = now.with_timezone(&tz).date_naive();
            let view = View {
                nav: nav.clone(),
                span: calendar.span(),
                day: calendar.anchor(today),
                scope: chart.scope(),
                chart_day: chart.anchor(today),
                cursor: chart.cursor(),
                money: if screen == Screen::Chart {
                    chart.money
                } else {
                    calendar.money
                },
                price,
                dynamic: theme.mode() == Mode::Dynamic,
                since,
            };
            if saved.as_ref() != Some(&view) {
                view::save(file, &view);
                saved = Some(view);
            }
        }
    }
}

fn unix_now() -> f64 {
    SystemClock.now().timestamp_millis() as f64 / 1000.0
}

fn is_history(ev: &ModuleEvent) -> bool {
    matches!(
        ev,
        ModuleEvent::Buckets(_) | ModuleEvent::HistoryUnavailable
    )
}

/// Hand an event to the screens that use it; true when `screen` changed. The
/// fold's output feeds every screen: calendar and chart draw it, and the live
/// screen needs today's running total.
fn feed(
    ev: ModuleEvent,
    live: &mut Live,
    calendar: &mut Calendar,
    chart: &mut Chart,
    screen: Screen,
) -> bool {
    let mut dirty = false;
    if is_history(&ev) {
        dirty |= chart.apply(ev.clone()) && screen == Screen::Chart;
        dirty |= calendar.apply(ev.clone()) && screen == Screen::Calendar;
    }
    dirty | live.apply(ev)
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
