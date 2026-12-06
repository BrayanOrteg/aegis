//! Event loop, R7 owner, and the single worker thread that reads files.
//!
//! Rule (README): module data loading is always off-thread. The UI thread never
//! opens a file — it only drains `ModuleEvent`s.

use crate::anim::Anim;
use crate::data::bucket::Bucket;
use crate::data::clock::{Clock, SystemClock, local_tz};
use crate::data::csv::{self, Sample};
use crate::data::store::Store;
use crate::modules::energy::history::{self, History};
use crate::modules::energy::live::{self, Live};
use crate::screen::{Range, Screen};
use crate::tariff::{Price, Tariff};
use crate::theme::{Theme, dms};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::widgets::Block;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

/// 500 ms tick (TP §4): the history's tide phase moves at this rate.
pub const TICK: Duration = Duration::from_millis(500);

/// How long the beam takes to draw in a new sample's segment.
pub const SWEEP: Duration = Duration::from_millis(600);

/// Frame cap while the beam sweeps: `$AEGIS_FPS` (1–60), default 15. Nothing
/// else in the app animates faster than the 500 ms tick.
pub fn fps_cap() -> u32 {
    std::env::var("AEGIS_FPS")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map_or(15, |f| f.clamp(1, 60))
}

/// Cell height / width in pixels, so the tube stays round. The terminal
/// reports its pixel size on most emulators; `$AEGIS_CELL_ASPECT` overrides,
/// and 2.0 (the usual monospace cell) is the fallback.
pub fn cell_aspect() -> f64 {
    if let Some(a) = std::env::var("AEGIS_CELL_ASPECT")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
    {
        return a.clamp(1.0, 3.5);
    }
    match ratatui::crossterm::terminal::window_size() {
        Ok(ws) if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 => {
            let cw = f64::from(ws.width) / f64::from(ws.columns);
            let ch = f64::from(ws.height) / f64::from(ws.rows);
            (ch / cw).clamp(1.0, 3.5)
        }
        _ => 2.0,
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
    /// Animation phase; a screen that does not animate ignores it.
    pub phase: u64,
    /// Which contract rate the money on screen answers for (`p`).
    pub price: Price,
}

/// R7 module event set.
#[derive(Clone, Debug)]
pub enum ModuleEvent {
    Samples(Vec<Sample>),
    Buckets(Vec<Bucket>),
    /// The live source is unusable (absent, torn, permission).
    LoadFailed(String),
    /// `hourly.tsv` is corrupt: the TUI never repairs it, the fold does.
    HistoryUnavailable,
}

pub fn run(csv_path: PathBuf, data_dir: PathBuf, tariff: Tariff) -> io::Result<()> {
    let (tx, rx) = channel::<ModuleEvent>();
    let (kick_tx, kick_rx) = channel::<()>();
    let store = Store { dir: data_dir };
    std::thread::spawn(move || worker(csv_path, store, tx, kick_rx));

    let mut theme = Theme::load(dms::default_path());
    theme.start_fixed();
    let mut terminal = ratatui::init();
    let mouse = MouseGuard::on()?;
    let res = event_loop(&mut terminal, &mut theme, &tariff, rx, kick_tx);
    drop(mouse); // before restore, so the disable lands on the alt screen
    ratatui::restore();
    res
}

/// Click-only mouse capture plus focus reports. `crossterm`'s
/// `EnableMouseCapture` also turns on motion tracking (1003), which would make
/// every pointer move a redraw. Focus reports (1004) let the app stop drawing
/// while its window is in the background; a terminal without them simply
/// never reports a loss of focus.
struct MouseGuard;

impl MouseGuard {
    fn on() -> io::Result<MouseGuard> {
        let mut out = io::stdout();
        out.write_all(b"\x1b[?1000h\x1b[?1006h\x1b[?1004h")?;
        out.flush()?;
        Ok(MouseGuard)
    }
}

impl Drop for MouseGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[?1004l\x1b[?1000l\x1b[?1006l");
        let _ = out.flush();
    }
}

/// Draws only when something on screen changed: a key, a resize, focus, new
/// data, the theme, the sample age's second, the history tick, or the beam's
/// sweep. Without focus it draws only for new data, with no animation.
fn event_loop(
    terminal: &mut DefaultTerminal,
    theme: &mut Theme,
    tariff: &Tariff,
    rx: Receiver<ModuleEvent>,
    kick: Sender<()>,
) -> io::Result<()> {
    let tz = local_tz();
    let mut live = Live::default();
    live.aspect = cell_aspect();
    let mut history = History::default();
    let mut screen = Screen::Live;
    let mut anim = Anim::default();
    let mut price = Price::default();
    let frame = Duration::from_secs(1) / fps_cap();

    let mut dirty = true;
    let mut focused = true;
    let mut sweep_from: Option<Instant> = None;
    let mut last_tick = Instant::now();
    let mut last_theme = Instant::now();
    let mut drawn_second = 0i64;

    loop {
        let timeout = if sweep_from.is_some() {
            frame
        } else if !focused {
            Duration::from_secs(1) // only to drain the worker
        } else if screen == Screen::History {
            TICK.saturating_sub(last_tick.elapsed())
        } else {
            // until the next wall-clock second, when the age text changes
            let ms = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_millis());
            Duration::from_millis(u64::from(1000 - ms.min(999)))
        };
        if event::poll(timeout)? {
            // Any handled event redraws; an ignored one (a key release) must
            // not cancel a redraw that was already due.
            let mut handled = true;
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    if k.code == KeyCode::Char('q') || k.code == KeyCode::Esc {
                        return Ok(());
                    }
                    let action = match screen {
                        Screen::Live => live.on_key(k),
                        Screen::History => history.on_key(k.code),
                    };
                    if action == Action::Quit {
                        return Ok(());
                    }
                    if let Some(r) = Range::from_key(k.code) {
                        history.set_range(r);
                        screen = Screen::History;
                    }
                    match k.code {
                        KeyCode::Char('c') => theme.toggle(),
                        KeyCode::Char('r') => {
                            let _ = kick.send(()); // worker re-reads now
                        }
                        KeyCode::Char('l') => screen = Screen::Live,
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
                    if screen == Screen::History {
                        history.on_mouse(m.column, m.row);
                    }
                }
                Event::Resize(_, _) => live.aspect = cell_aspect(),
                Event::FocusLost => {
                    focused = false;
                    sweep_from = None;
                    live.sweep = 1.0;
                }
                Event::FocusGained => focused = true,
                _ => handled = false,
            }
            dirty |= handled;
        }

        if last_theme.elapsed() >= TICK {
            last_theme = Instant::now();
            dirty |= theme.refresh();
        }
        let before = live.newest_t();
        while let Ok(ev) = rx.try_recv() {
            // The fold's output feeds both screens: history draws it, and the
            // live screen needs today's running total.
            if matches!(
                ev,
                ModuleEvent::Buckets(_) | ModuleEvent::HistoryUnavailable
            ) {
                history.apply(ev.clone());
            }
            dirty |= live.apply(ev);
        }
        // A new sample: the beam draws its segment in, if anyone is looking.
        if before.is_some() && live.newest_t() > before && focused && screen == Screen::Live {
            sweep_from = Some(Instant::now());
        }
        if let Some(t0) = sweep_from {
            let k = t0.elapsed().as_secs_f64() / SWEEP.as_secs_f64();
            live.sweep = k.min(1.0);
            if k >= 1.0 {
                sweep_from = None;
            }
            dirty = true;
        }
        if focused && screen == Screen::History && last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            anim.advance();
            dirty = true;
        }
        let now = SystemClock.now();
        if focused && screen == Screen::Live && now.timestamp() != drawn_second {
            dirty = true;
        }
        if !dirty {
            continue;
        }
        dirty = false;
        drawn_second = now.timestamp();

        terminal.draw(|f| {
            let area = f.area();
            if screen == Screen::History
                && (area.width < history::MIN_W || area.height < history::MIN_H)
            {
                // A terminal-level refusal, so history cannot skip it either.
                crate::modules::refuse(f, area, theme, (history::MIN_W, history::MIN_H));
                return;
            }
            f.render_widget(Block::default().style(crate::modules::screen(theme)), area);
            let ctx = FrameCtx {
                theme,
                tariff,
                now,
                tz,
                phase: anim.phase(),
                price,
            };
            match screen {
                Screen::Live => live.render(f, area, &ctx),
                Screen::History => history.render(f, area, &ctx),
            }
        })?;
    }
}

/// One thread, one job: keep the UI's snapshots fresh.
///
/// CUJ 4: a read that comes back empty is retried once after 200 ms before the
/// panel is allowed to say anything, so a mid-rewrite file is not "no data".
fn worker(csv_path: PathBuf, store: Store, tx: Sender<ModuleEvent>, kick: Receiver<()>) {
    let mut first = true;
    let mut hourly_mtime: Option<SystemTime> = None;
    loop {
        let _ = kick.recv_timeout(Duration::from_secs(1));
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

        // Derived data changes once per fold; reload only when it moved.
        let mt = std::fs::metadata(store.hourly_path())
            .and_then(|m| m.modified())
            .ok();
        if mt.is_some() && mt != hourly_mtime {
            hourly_mtime = mt;
            let ev = match store.load_hourly() {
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
