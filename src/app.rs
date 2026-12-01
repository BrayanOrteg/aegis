//! Event loop, R7 owner, and the single worker thread that reads files.
//!
//! Rule (README): module data loading is always off-thread. The UI thread never
//! opens a file — it only drains `ModuleEvent`s.

use crate::anim::Anim;
use crate::data::bucket::Bucket;
use crate::data::clock::{Clock, SystemClock, local_tz};
use crate::data::csv::{self, Sample};
use crate::data::store::Store;
use crate::modules::energy::history::History;
use crate::modules::energy::live::{self, Live};
use crate::screen::{Range, Screen};
use crate::theme::{Theme, dms};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::widgets::Block;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

/// 500 ms tick (TP §4): the sample age and the tide phase move at this rate.
pub const TICK: Duration = Duration::from_millis(500);

/// Longest CSV tail the live panel keeps (`n` for `tail_rows`).
pub const TAIL: usize = 240;

/// R7 action set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Redraw,
    Quit,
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

pub fn run(csv_path: PathBuf, data_dir: PathBuf) -> io::Result<()> {
    let (tx, rx) = channel::<ModuleEvent>();
    let (kick_tx, kick_rx) = channel::<()>();
    let store = Store { dir: data_dir };
    std::thread::spawn(move || worker(csv_path, store, tx, kick_rx));

    let mut terminal = ratatui::init();
    let res = event_loop(
        &mut terminal,
        &mut Theme::load(dms::default_path()),
        rx,
        kick_tx,
    );
    ratatui::restore();
    res
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    theme: &mut Theme,
    rx: Receiver<ModuleEvent>,
    kick: Sender<()>,
) -> io::Result<()> {
    let tz = local_tz();
    let mut live = Live::default();
    let mut history = History::default();
    let mut screen = Screen::Live;
    let mut anim = Anim::default();

    loop {
        // Blocks up to one tick; a key arriving earlier is the same as a tick.
        if event::poll(TICK)? {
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
                        _ => {}
                    }
                }
                Event::Resize(_, _) => {}
                // FocusIn/FocusOut are ignored on purpose: the only thing they
                // would gate is the tide/glitch phase, which costs 12 rows of
                // cells per tick.
                _ => {}
            }
        }

        anim.advance();
        theme.refresh();
        while let Ok(ev) = rx.try_recv() {
            match ev {
                ModuleEvent::Buckets(_) | ModuleEvent::HistoryUnavailable => history.apply(ev),
                other => live.apply(other),
            }
        }
        let now = SystemClock.now();

        terminal.draw(|f| {
            let area = f.area();
            if matches!(live::band(area.width, area.height), live::Band::Refuse) {
                // A terminal-level refusal, so history cannot skip it either.
                crate::modules::refuse(f, area, theme);
                return;
            }
            f.render_widget(Block::default().style(crate::modules::screen(theme)), area);
            match screen {
                Screen::Live => live.render(f, area, theme, now.timestamp()),
                Screen::History => history.render(f, area, theme, now, tz, anim.phase()),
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
