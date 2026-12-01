//! Event loop, R7 owner, and the single worker thread that reads files.
//!
//! Rule (README): module data loading is always off-thread. The UI thread never
//! opens a file — it only drains `ModuleEvent`s.

use crate::data::clock::{Clock, SystemClock};
use crate::data::csv::{self, Sample};
use crate::modules::energy::live::{self, Live};
use crate::theme::{Theme, dms};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::widgets::Block;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// 500 ms tick (TP §4): the sample age is the only thing that changes.
pub const TICK: Duration = Duration::from_millis(500);

/// Longest CSV tail the live panel keeps (`n` for `tail_rows`).
pub const TAIL: usize = 240;

/// R7 action set. `Switch(Screen)` joins it with the history screen (Phase 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Redraw,
    Quit,
}

/// R7 module event set. `Buckets` joins it with the history screen (Phase 4).
#[derive(Clone, Debug)]
pub enum ModuleEvent {
    Samples(Vec<Sample>),
    LoadFailed(String),
}

pub fn run(csv_path: PathBuf) -> io::Result<()> {
    let (tx, rx) = channel::<ModuleEvent>();
    let (kick_tx, kick_rx) = channel::<()>();
    std::thread::spawn(move || worker(csv_path, tx, kick_rx));

    let mut terminal = ratatui::init();
    let res = event_loop(
        &mut terminal,
        &mut Theme::load(dms::default_path()),
        &mut Live::default(),
        rx,
        kick_tx,
    );
    ratatui::restore();
    res
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    theme: &mut Theme,
    live: &mut Live,
    rx: Receiver<ModuleEvent>,
    kick: Sender<()>,
) -> io::Result<()> {
    loop {
        // Blocks up to one tick; a key arriving earlier is the same as a tick.
        if event::poll(TICK)? {
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    if live.on_key(k) == Action::Quit {
                        return Ok(());
                    }
                    match k.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                        KeyCode::Char('c') => theme.toggle(),
                        KeyCode::Char('r') => {
                            let _ = kick.send(()); // worker re-reads now
                        }
                        _ => {}
                    }
                }
                Event::Resize(_, _) => {}
                // FocusIn/FocusOut only matter to the animations (Phase 4).
                _ => {}
            }
        }

        theme.refresh();
        while let Ok(ev) = rx.try_recv() {
            live.apply(ev);
        }
        let now = SystemClock.now().timestamp();
        live.on_tick(&SystemClock);

        terminal.draw(|f| {
            let area = f.area();
            f.render_widget(Block::default(), area);
            live.render(f, area, theme, now);
        })?;
    }
}

/// One thread, one job: keep the UI's snapshot of the CSV fresh.
///
/// CUJ 4: a read that comes back empty is retried once after 200 ms before the
/// panel is allowed to say anything, so a mid-rewrite file is not "no data".
fn worker(path: PathBuf, tx: Sender<ModuleEvent>, kick: Receiver<()>) {
    let mut first = true;
    loop {
        let _ = kick.recv_timeout(Duration::from_secs(1));
        let mut ev = read_once(&path);
        if first {
            if matches!(&ev, ModuleEvent::Samples(s) if s.is_empty()) {
                std::thread::sleep(Duration::from_millis(200));
                ev = read_once(&path);
            }
            first = false;
        }
        if tx.send(ev).is_err() {
            return; // the TUI is gone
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
