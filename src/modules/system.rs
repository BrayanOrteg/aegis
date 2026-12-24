//! System: who uses the PC. Four boxes (CPU, GPU, RAM, disk) over a list
//! with one row per app; a box filters the list by what it shows.
//!
//! The rows come from the hardware thread (`hw::apps`) every 2 s while this
//! screen can be seen. The selection follows the app, not its place, and
//! nothing here moves by itself: the channels rise when the screen opens, and an
//! app's state turns its letters when it changes.
//!
//! `x` closes the selected app (`hw::close`), after a dialog that holds the
//! list still and takes every key.

use super::sensors::{
    self, Curve, DASH, draw_lamps, draw_trace, gib, heat, of_total, percent, show,
};
use crate::app::{Action, FrameCtx};
use crate::hw::apps::{App, Key};
use crate::hw::close::{self, Context, Id, Order, Outcome, Reason};
use crate::hw::proc::{Engine, Proc};
use crate::hw::{self, DiskIo, Hardware, Sample, Series, Want};
use crate::modules::energy::live;
use crate::theme::{Role, Roles};
use crate::ui::dialog::{Answer, Dialog};
use crate::ui::input::Input;
use crate::ui::kit::{Canvas, Line, fit};
use crate::ui::menu::{Item, Menu, Pick};
use crate::ui::mini::{self, Sketch};
use crate::ui::tween::Tween;
use crate::ui::{flip, leds, panel, scope, strokes};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;

/// Smallest area drawn (the tab bar takes one more row).
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 20;
/// From this size the boxes have their curves; smaller, they are one line.
pub const FULL: (u16, u16) = (92, 26);
/// Past this width of the list its columns grow, all of them: the eye would
/// lose the row on its way from the name to the numbers.
const LIST_W: i32 = 100;
/// The column of the state, where there is one.
const STATE_W: i32 = 15;
/// Frames a second while something changes.
const FPS: f64 = 30.0;
/// Where the list's title starts.
const TITLE_X: i32 = 3;
/// With the search from this column on, the title and the steps of a closing
/// fit in a line.
const STEPS_BESIDE: i32 = 78;
const GIB: f64 = (1u64 << 30) as f64;

/// What the list is about, on its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// Everything, by CPU.
    #[default]
    None,
    Cpu,
    Gpu,
    Ram,
    Disk,
}

impl Filter {
    /// In the order of the arrows.
    const ALL: [Filter; 5] = [
        Filter::None,
        Filter::Cpu,
        Filter::Gpu,
        Filter::Ram,
        Filter::Disk,
    ];

    fn name(self) -> &'static str {
        match self {
            Filter::None | Filter::Cpu => "CPU",
            Filter::Gpu => "GPU",
            Filter::Ram => "RAM",
            Filter::Disk => "Disco",
        }
    }
}

/// A row: an app, or one of its processes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    app: Key,
    pid: Option<i32>,
}

/// Where the last frame put things, for the mouse and the page keys.
#[derive(Debug, Default)]
struct Layout {
    boxes: Vec<(Rect, Filter)>,
    search: Option<Rect>,
    /// "x cerrar" in the bottom line.
    close: Option<Rect>,
    rows: Vec<(Rect, Place)>,
    /// Rows that fit.
    page: usize,
}

/// What a row's menu offers. More may come; each one is an item here and a
/// branch in `System::act`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Close,
    Force,
}

/// The question on screen, and what it is about.
#[derive(Debug)]
struct Question {
    dialog: Dialog,
    app: Key,
    /// The app's processes when it was asked.
    of: Vec<Id>,
    force: bool,
}

/// An app that was told to close.
#[derive(Debug)]
struct Closing {
    app: Key,
    name: String,
    of: Vec<Id>,
    force: bool,
    /// It is still there after its time.
    stuck: bool,
}

/// How an app is, on its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Open,
    Closing,
    Stuck,
    /// "otros": nobody lets aegis look.
    Shut,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Open => "abierta",
            State::Closing => "cerrando…",
            State::Stuck => "no responde",
            State::Shut => "sin acceso",
        }
    }

    /// Its light, and the colours of the light and of the name.
    fn look(self) -> (&'static str, Role, Role) {
        match self {
            State::Open => ("●", Role::Dim, Role::Dim),
            State::Closing => ("○", Role::Info, Role::Info),
            State::Stuck => ("●", Role::Warn, Role::Warn),
            State::Shut => ("○", Role::Dim, Role::Dim),
        }
    }
}

/// A line over the list, for a key or a few readings.
#[derive(Debug)]
struct Notice {
    text: String,
    role: Role,
    left: u8,
}

#[derive(Debug, Default)]
pub struct System {
    pub filter: Filter,
    /// Who is asking to close an app.
    pub context: Context,
    /// `None` until the first reading since the screen was opened.
    apps: Option<Vec<App>>,
    search: Input,
    /// The search takes every key.
    typing: bool,
    /// `None` is the first row, whatever it is.
    selected: Option<Place>,
    /// The app whose processes show.
    open: Option<Key>,
    /// The selection's place in the list, for when what it was on ends.
    at: Cell<usize>,
    /// The first row on screen.
    top: Cell<usize>,
    layout: RefCell<Layout>,
    question: Option<Question>,
    /// What can be done with the selected app, from a right click.
    menu: Option<Menu<Act>>,
    /// The list that came while the question or the menu was open.
    next: Option<Vec<App>>,
    closing: Vec<Closing>,
    notice: Option<Notice>,
    /// What was confirmed and nobody took yet.
    order: Option<Order>,
    /// The channels' drawings rise.
    rise: Tween,
    /// The app whose state changed last, what it was, and its letters.
    turned: Option<(Key, State)>,
    turning: Tween,
    /// How many times the mini window changed what it is about.
    leads: usize,
}

/// What a row is made of.
#[derive(Clone, Copy)]
struct Row<'a> {
    app: &'a App,
    proc: Option<&'a Proc>,
}

impl Row<'_> {
    fn place(&self) -> Place {
        Place {
            app: self.app.key.clone(),
            pid: self.proc.map(|p| p.pid),
        }
    }

    fn cpu(&self) -> Option<f64> {
        self.proc.map_or(self.app.cpu, |p| p.cpu)
    }

    fn time(&self) -> Option<f64> {
        self.proc.map_or(self.app.time, |p| Some(p.time))
    }

    fn mem(&self) -> Option<u64> {
        self.proc.map_or(self.app.mem, |p| p.mem)
    }

    fn gpu(&self) -> Option<f64> {
        let Some(p) = self.proc else {
            return self.app.gpu;
        };
        p.gpu?.engines?.into_iter().reduce(f64::max)
    }

    fn engine(&self) -> Option<Engine> {
        let Some(p) = self.proc else {
            return self.app.engine;
        };
        let engines = p.gpu?.engines?;
        let busy = Engine::ALL.into_iter().zip(engines);
        busy.filter(|e| e.1 > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|e| e.0)
    }

    fn vram(&self) -> Option<u64> {
        self.proc.map_or(self.app.vram, |p| Some(p.gpu?.vram))
    }

    fn io(&self) -> Option<DiskIo> {
        self.proc.map_or(self.app.io, |p| p.io)
    }

    /// What it is ordered by, as precise as it reads: two idle apps must not
    /// swap places every 2 s for what nobody sees.
    fn weight(&self, filter: Filter) -> (Option<i64>, u64) {
        let tenths = |v: Option<f64>| v.map(|v| (v * 10.0).round() as i64);
        let mem = self.mem().unwrap_or(0);
        match filter {
            Filter::None | Filter::Cpu => (tenths(self.cpu()), mem),
            Filter::Gpu => (tenths(self.gpu()), self.vram().unwrap_or(0)),
            Filter::Ram => (self.mem().map(|b| ((b + (1 << 19)) >> 20) as i64), 0),
            Filter::Disk => (self.io().map(|d| ((d.read + d.written) / 1e3) as i64), mem),
        }
    }
}

fn heaviest_first(a: &Row, b: &Row, filter: Filter) -> Ordering {
    b.weight(filter)
        .cmp(&a.weight(filter))
        .then_with(|| a.app.name.cmp(&b.app.name))
        .then_with(|| a.app.key.cmp(&b.app.key))
        .then_with(|| a.proc.map(|p| p.pid).cmp(&b.proc.map(|p| p.pid)))
}

impl System {
    /// What this screen needs read.
    pub fn want(&self) -> Want {
        Want {
            processes: true,
            io: self.filter == Filter::Disk,
            ..Want::default()
        }
    }

    /// A new list. What was selected may have ended: the row that took its
    /// place is selected. Under a question it waits.
    pub fn apply(&mut self, apps: Vec<App>) {
        if self.asking() {
            self.next = Some(apps);
            return;
        }
        // one that ended later than its time is closed too
        let lives = |c: &Closing| apps.iter().any(|a| same(a, &c.app, &c.of));
        self.closing.retain(|c| !c.stuck || lives(c));
        if let Some(n) = &mut self.notice {
            n.left = n.left.saturating_sub(1);
        }
        self.notice.take_if(|n| n.left == 0);
        if self.apps.is_none() {
            self.rise.start();
        }
        self.apps = Some(apps);
        let Some(place) = &self.selected else {
            return;
        };
        let rows = self.rows();
        let alive = rows.iter().any(|r| r.place() == *place);
        if !alive {
            let app = rows.iter().find(|r| r.app.key == place.app);
            let next = app.or_else(|| rows.get(self.at.get().min(rows.len().saturating_sub(1))));
            self.selected = next.map(Row::place);
        }
    }

    /// Out of sight: what it had is old by the time it is seen again.
    pub fn forget(&mut self) {
        self.cancel();
        self.apps = None;
    }

    /// Nobody can see the question any more: it is a no.
    pub fn cancel(&mut self) {
        self.question = None;
        self.menu = None;
        self.release();
    }

    /// The list goes on, with what came while it was held.
    fn release(&mut self) {
        if let Some(apps) = self.next.take() {
            self.apply(apps);
        }
    }

    /// The question or the menu takes every key and click.
    pub fn asking(&self) -> bool {
        self.question.is_some() || self.menu.is_some()
    }

    /// What was just confirmed, once.
    pub fn order(&mut self) -> Option<Order> {
        self.order.take()
    }

    /// Another tab: what was written stays, and the keys are keys again.
    pub fn leave(&mut self) {
        self.typing = false;
    }

    /// Seconds between frames, while something changes.
    pub fn frames(&self) -> Option<f64> {
        (self.rise.running() || self.turning.running()).then_some(1.0 / FPS)
    }

    pub fn animate(&mut self, t: f64) {
        self.rise.step(t);
        self.turning.step(t);
    }

    fn turn_from(&mut self, app: Key, was: State) {
        self.turned = Some((app, was));
        self.turning.start();
    }

    fn state(&self, app: &App) -> State {
        if app.key == Key::Rest {
            return State::Shut;
        }
        // the process it was asked of may be gone
        match self.closing.iter().find(|c| same(app, &c.app, &c.of)) {
            Some(c) if c.stuck => State::Stuck,
            Some(_) => State::Closing,
            None => State::Open,
        }
    }

    /// It was just opened and has nothing to show yet.
    pub fn waiting(&self) -> bool {
        self.apps.is_none()
    }

    /// The rows in order: the apps that match the search, the open one's
    /// processes under it, and "otros" at the end.
    fn rows(&self) -> Vec<Row<'_>> {
        let Some(apps) = &self.apps else {
            return Vec::new();
        };
        let text = self.search.text().trim().to_lowercase();
        let found = |name: &str| name.to_lowercase().contains(&text);
        let mut list: Vec<Row> = apps
            .iter()
            .filter(|a| match a.key {
                Key::Rest => text.is_empty(),
                _ => found(&a.name) || a.procs.iter().any(|p| found(&p.name)),
            })
            .map(|app| Row { app, proc: None })
            .collect();
        list.sort_by(|a, b| {
            let last = |r: &Row| r.app.key == Key::Rest;
            last(a)
                .cmp(&last(b))
                .then_with(|| heaviest_first(a, b, self.filter))
        });
        if let Some(i) = list
            .iter()
            .position(|r| Some(&r.app.key) == self.open.as_ref())
        {
            let app = list[i].app;
            let mut procs: Vec<Row> = app
                .procs
                .iter()
                .map(|p| Row { app, proc: Some(p) })
                .collect();
            procs.sort_by(|a, b| heaviest_first(a, b, self.filter));
            list.splice(i + 1..i + 1, procs);
        }
        list
    }

    /// The selection's place in `rows`.
    fn index(&self, rows: &[Row]) -> usize {
        self.selected
            .as_ref()
            .and_then(|p| rows.iter().position(|r| r.place() == *p))
            .unwrap_or(0)
    }

    /// `x`: asks whether to close the selected app, or says why not.
    fn ask(&mut self) -> Action {
        let rows = self.rows();
        let Some(app) = rows.get(self.index(&rows)).map(|r| r.app) else {
            return Action::None;
        };
        let apps = self.apps.as_deref().unwrap_or_default();
        if let Err(why) = close::check(app, apps, &self.context) {
            return self.say(format!("no se cierra: {}", refusal(why)), Role::Warn);
        }
        let closing = self.closing.iter().find(|c| same(app, &c.app, &c.of));
        let force = closing.is_some_and(|c| c.stuck);
        if closing.is_some() && !force {
            let text = format!("ya se le pidió a {} que cierre", app.name);
            return self.say(text, Role::Dim);
        }
        self.question = Some(Question {
            dialog: if force {
                force_dialog(app)
            } else {
                close_dialog(app, &close::inside(app, apps))
            },
            app: app.key.clone(),
            of: app.procs.iter().map(Id::from).collect(),
            force,
        });
        Action::Redraw
    }

    fn say(&mut self, text: String, role: Role) -> Action {
        // about 6 s
        self.notice = Some(Notice {
            text,
            role,
            left: 4,
        });
        Action::Redraw
    }

    fn answer(&mut self, answer: Answer) {
        if answer == Answer::Open {
            return;
        }
        let question = self.question.take();
        // the app as it is now, not as it was when it was asked
        self.release();
        let Some(q) = question.filter(|_| answer == Answer::Yes) else {
            return;
        };
        let apps = self.apps.as_deref().unwrap_or_default();
        let Some(app) = apps.iter().find(|a| same(a, &q.app, &q.of)) else {
            self.say("ya no estaba abierta".into(), Role::Dim);
            return;
        };
        if let Err(why) = close::check(app, apps, &self.context) {
            self.say(format!("no se cierra: {}", refusal(why)), Role::Warn);
            return;
        }
        let order = if q.force {
            Order::force(app)
        } else {
            Order::ask(app)
        };
        let was = self.state(app);
        let closing = Closing {
            app: q.app,
            name: app.name.clone(),
            of: order.all.clone(),
            force: q.force,
            stuck: false,
        };
        self.turn_from(closing.app.clone(), was);
        self.closing.retain(|c| c.app != closing.app);
        self.closing.push(closing);
        self.order = Some(order);
    }

    /// What came of an order.
    pub fn closed(&mut self, app: &Key, outcome: Outcome) {
        let Some(i) = self.closing.iter().position(|c| c.app == *app) else {
            return;
        };
        let name = self.closing[i].name.clone();
        let (text, role) = match outcome {
            Outcome::Closed => (format!("{name} se cerró"), Role::Ok),
            Outcome::Gone => (format!("{name} ya no estaba abierta"), Role::Dim),
            Outcome::Denied => (format!("sin permiso para cerrar {name}"), Role::Warn),
            Outcome::Alive => (format!("{name} no responde · x para forzar"), Role::Warn),
        };
        if outcome == Outcome::Alive {
            self.closing[i].stuck = true;
            self.turn_from(app.clone(), State::Closing);
        } else {
            self.closing.remove(i);
        }
        self.say(text, role);
    }

    /// What the selected app's menu offers now: one item for closing, the
    /// one that `x` would do, dimmed with its reason when it cannot.
    fn actions(&self) -> Vec<Item<Act>> {
        let rows = self.rows();
        let Some(app) = rows.get(self.index(&rows)).map(|r| r.app) else {
            return Vec::new();
        };
        let apps = self.apps.as_deref().unwrap_or_default();
        let closing = self.closing.iter().find(|c| same(app, &c.app, &c.of));
        let close = match closing {
            Some(c) if c.stuck => Item::new("Forzar cierre", Act::Force),
            Some(_) => Item::new("Cerrar", Act::Close).off("ya se le pidió que cierre".into()),
            None => Item::new("Cerrar", Act::Close),
        };
        let close = match close::check(app, apps, &self.context) {
            Err(why) => close.off(refusal(why).into()),
            Ok(()) => close,
        };
        vec![close]
    }

    fn act(&mut self, act: Act) {
        match act {
            // `x` knows which of the two it is
            Act::Close | Act::Force => {
                self.ask();
            }
        }
    }

    fn pick(&mut self, pick: Pick<Act>) {
        if pick == Pick::Open {
            return;
        }
        self.menu = None;
        if let Pick::Chose(act) = pick {
            self.act(act); // on the list as it was when the menu opened
        }
        if self.question.is_none() {
            self.release();
        }
    }

    pub fn on_key(&mut self, k: KeyEvent) -> Action {
        if let Some(m) = &mut self.menu {
            let pick = m.on_key(k);
            self.pick(pick);
            return Action::Redraw;
        }
        if let Some(q) = &mut self.question {
            let answer = q.dialog.on_key(k);
            self.answer(answer);
            return Action::Redraw;
        }
        let said = self.notice.take().is_some();
        match self.list_key(k) {
            Action::None if said => Action::Redraw,
            action => action,
        }
    }

    fn list_key(&mut self, k: KeyEvent) -> Action {
        let page = self.layout.borrow().page.max(1) as isize;
        match k.code {
            KeyCode::Up => return self.step(-1),
            KeyCode::Down => return self.step(1),
            KeyCode::PageUp => return self.step(-page),
            KeyCode::PageDown => return self.step(page),
            _ => {}
        }
        if self.typing {
            return self.type_key(k);
        }
        match k.code {
            KeyCode::Char('/') => {
                self.typing = true;
                Action::Redraw
            }
            KeyCode::Left => self.turn(-1),
            KeyCode::Right => self.turn(1),
            KeyCode::Home => self.step(isize::MIN),
            KeyCode::End => self.step(isize::MAX),
            KeyCode::Enter => self.unfold(),
            KeyCode::Char('x') => self.ask(),
            KeyCode::Esc | KeyCode::Backspace => self.undo(),
            _ => Action::Ignored,
        }
    }

    /// The search takes every key, so that a `q` or a `4` is text.
    fn type_key(&mut self, k: KeyEvent) -> Action {
        match k.code {
            KeyCode::Esc => {
                self.typing = false;
                self.search.clear();
            }
            KeyCode::Enter => self.typing = false,
            _ if self.search.on_key(k) => {}
            _ => return Action::None,
        }
        if k.code != KeyCode::Enter {
            self.selected = None;
        }
        Action::Redraw
    }

    /// Esc undoes one thing: the search, the open app, the filter. With
    /// nothing to undo it is not used, and the app goes Home.
    fn undo(&mut self) -> Action {
        match self.undoes() {
            Undo::Search => {
                self.search.clear();
                self.selected = None;
            }
            Undo::Open => {
                // its processes go; the selection stays on the app
                if let Some(p) = &mut self.selected
                    && Some(&p.app) == self.open.as_ref()
                {
                    p.pid = None;
                }
                self.open = None;
            }
            Undo::Filter => self.set_filter(Filter::None),
            Undo::Nothing => return Action::Ignored,
        }
        Action::Redraw
    }

    fn undoes(&self) -> Undo {
        if self.typing || !self.search.is_empty() {
            Undo::Search
        } else if self.open.is_some() {
            Undo::Open
        } else if self.filter != Filter::None {
            Undo::Filter
        } else {
            Undo::Nothing
        }
    }

    /// Another box, and its heaviest app first.
    fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.selected = None;
    }

    fn turn(&mut self, by: isize) -> Action {
        let at = Filter::ALL.iter().position(|&f| f == self.filter);
        let to = at.unwrap_or(0).checked_add_signed(by);
        match to.and_then(|i| Filter::ALL.get(i)) {
            Some(&f) => {
                self.set_filter(f);
                Action::Redraw
            }
            None => Action::None,
        }
    }

    fn step(&mut self, by: isize) -> Action {
        let rows = self.rows();
        let Some(last) = rows.len().checked_sub(1) else {
            return Action::None;
        };
        let at = self.index(&rows);
        // one by one, the list is a circle; by pages it ends
        let to = match by {
            1 if at == last => 0,
            -1 if at == 0 => last,
            _ => at.saturating_add_signed(by).min(last),
        };
        let place = rows[to].place();
        self.at.set(to);
        self.selected = Some(place);
        Action::Redraw
    }

    /// Shows the processes of the selected app, or hides them.
    fn unfold(&mut self) -> Action {
        let rows = self.rows();
        let Some(row) = rows.get(self.index(&rows)) else {
            return Action::None;
        };
        let key = row.app.key.clone();
        self.selected = Some(Place {
            app: key.clone(),
            pid: None,
        });
        self.open = (self.open.as_ref() != Some(&key)).then_some(key);
        Action::Redraw
    }

    /// A right click on a row selects it and opens its menu there; on
    /// another row while one is open, moves it. Returns whether anything was
    /// there.
    pub fn on_right_click(&mut self, col: u16, row: u16) -> bool {
        if self.question.is_some() {
            return false;
        }
        let at = Position::new(col, row);
        let layout = self.layout.borrow();
        let place = layout.rows.iter().find(|r| r.0.contains(at));
        let Some(place) = place.map(|r| r.1.clone()) else {
            return false;
        };
        drop(layout);
        self.notice = None;
        self.selected = Some(place);
        self.menu = Some(Menu::new(self.actions(), at));
        true
    }

    pub fn on_wheel(&mut self, down: bool) -> Action {
        if self.asking() {
            return Action::None;
        }
        self.step(if down { 1 } else { -1 })
    }

    /// A click on a box filters by it, or stops; on a row, selects it; twice,
    /// it is Enter. Returns whether anything was there.
    pub fn on_click(&mut self, col: u16, row: u16, double: bool) -> bool {
        if let Some(m) = &mut self.menu {
            let pick = m.on_click(col, row);
            self.pick(pick);
            return true;
        }
        if let Some(q) = &mut self.question {
            let answer = q.dialog.on_click(col, row);
            self.answer(answer);
            return true;
        }
        let at = Position::new(col, row);
        let layout = self.layout.borrow();
        let on_box = layout.boxes.iter().find(|b| b.0.contains(at)).map(|b| b.1);
        let on_row = layout.rows.iter().find(|r| r.0.contains(at));
        let on_row = on_row.map(|r| r.1.clone());
        let on_search = layout.search.is_some_and(|r| r.contains(at));
        let on_close = layout.close.is_some_and(|r| r.contains(at));
        drop(layout);
        if let Some(filter) = on_box {
            self.set_filter(if filter == self.filter {
                Filter::None
            } else {
                filter
            });
        } else if on_search {
            self.typing = true;
        } else if on_close {
            self.notice = None;
            self.ask();
        } else if on_row.is_some() {
            if double {
                // what the first click chose, even if it moved since
                self.unfold();
            } else {
                self.selected = on_row;
            }
        } else {
            return false;
        }
        true
    }

    /// The mini window's next protagonist.
    pub fn next_lead(&mut self) {
        self.leads += 1;
    }

    /// The GPU first: it is what a game is about.
    fn lead(&self) -> usize {
        (1 + self.leads) % 4
    }

    /// The always-on-top window: how much of each thing is in use, and of the
    /// one that leads, its last minutes and who uses the most of it.
    pub fn mini(&self, ctx: &FrameCtx, hw: &Hardware) -> Sketch {
        let now = ctx.now.timestamp();
        let empty = Sample::default();
        let s = hw.last.as_ref().unwrap_or(&empty);
        let stale = hw.last.is_none() || hw.stale(now).is_some();
        let mut m = Sketch::new(ctx.theme.roles(), stale);
        let dim = m.ink(Role::Dim);
        type Use = fn(&App) -> Option<f64>;
        let load = |v: f64| format!("{v:.0} %");
        let memory = |v: f64| size(v as u64);
        let (ram, vram) = (s.ram.total, s.gpu.vram_total);
        // its share in use; its past and what is all of it; an app's part, and
        // the least that counts
        type Thing<'a> = (
            &'a str,
            Option<f64>,
            (Series, f64),
            (Use, f64, &'a dyn Fn(f64) -> String),
            Role,
        );
        let whole = |b: Option<u64>| b.unwrap_or(1).max(1) as f64;
        let things: [Thing; 4] = [
            (
                "CPU",
                s.cpu.load,
                (Series::CpuLoad, 100.0),
                (|a| a.cpu, 0.5, &load),
                Role::Ok,
            ),
            (
                "GPU",
                s.gpu.load,
                (Series::GpuLoad, 100.0),
                (|a| a.gpu, 0.5, &load),
                Role::Ok,
            ),
            (
                "RAM",
                percent(s.ram.used, ram),
                (Series::Ram, whole(ram)),
                (|a| Some(a.mem? as f64), 1e6, &memory),
                Role::Highlight,
            ),
            (
                "VRAM",
                percent(s.gpu.vram_used, vram),
                (Series::Vram, whole(vram)),
                (|a| Some(a.vram? as f64), 1e6, &memory),
                Role::Highlight,
            ),
        ];
        for (i, (name, share, _, _, role)) in things.iter().enumerate() {
            let x = 106.0 + 44.0 * i as f32;
            let leads = i == self.lead();
            let (mut label, mut value) = (dim, m.ink(*role));
            if leads {
                (label, value) = (m.ink(Role::Fg).bold(), value.bold());
            }
            if share.is_none() {
                value = dim;
            }
            m.text(x, 8.0, name, label.sized(mini::SMALL));
            let text = share.map_or(DASH.into(), |v| format!("{v:.0}%"));
            m.text(x, 22.5, &text, value.sized(0.87));
            m.meter(x + 1.0, 29.0, 28.0, share.map(|v| v / 100.0), *role);
        }

        let (_, share, (series, all), (of, least, say), role) = things[self.lead()];
        let points = hw.history.series(series);
        let span = hw::KEPT as f64 * hw::EVERY;
        let past = hw::peaks(points, now, span, 90, hw::MAX_GAP);
        let past = past.into_iter().map(|v| v.map(|v| (v / all) as f32));
        m.line(59.0, past.collect(), role);

        let figure = share.map_or(DASH.into(), |v| format!("{v:.0}"));
        let ink = m.ink(if share.is_some() { role } else { Role::Dim });
        let x = m.text(0.0, 24.4, &figure, ink.bold().sized(mini::BIG));
        if share.is_some() {
            m.text(x + 4.0, 29.2, "%", ink.bold());
        }
        let top = self
            .apps
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|a| a.key != Key::Rest)
            .filter_map(|a| Some((a, of(a)?)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|t| t.1 >= least);
        match top {
            Some((app, v)) => {
                let name = m.ink(Role::Fg).bold();
                let x = m.text(0.0, 50.5, &fit(&app.name, 20), name);
                m.text(x + 9.0, 50.5, &say(v), dim.sized(mini::SMALL));
            }
            None => {
                m.text(0.0, 50.5, DASH, dim);
            }
        }
        m
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx, hw: &Hardware) {
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        let mut p = Painter {
            c: Canvas::new(f.buffer_mut(), area),
            roles: ctx.theme.roles(),
            area,
            hw,
            now: ctx.now.timestamp(),
            old: hw.stale(ctx.now.timestamp()),
            layout: Layout::default(),
        };
        p.frame(w, h, &live::clock(ctx));
        let full = area.width >= FULL.0 && area.height >= FULL.1;
        let mut y = 1;
        y += if full {
            p.channels(self, w, 5 + ((h - 19) / 4).clamp(2, 6))
        } else {
            p.summary(self, w)
        };
        let rows = self.rows();
        let lw = w - 4;
        if full {
            p.panel((1, y, w - 2, h - 1 - y));
            y += 1;
        }
        p.title(self, &rows, y, lw);
        let room = h - y - 3 - i32::from(full);
        p.list(self, &rows, y + 1, lw, room, full);
        p.keys(self, w, h);
        *self.layout.borrow_mut() = p.layout;
        if let Some(m) = &self.menu {
            m.draw(f.buffer_mut(), area, ctx.theme.roles());
        }
        if let Some(q) = &self.question {
            q.dialog.draw(f.buffer_mut(), area, ctx.theme.roles());
        }
    }
}

/// Whether `app` is the one called `key` that had the processes `of`, and not
/// a later one with the same name or number.
fn same(app: &App, key: &Key, of: &[Id]) -> bool {
    app.key == *key && app.procs.iter().any(|p| of.contains(&Id::from(p)))
}

fn refusal(why: Reason) -> &'static str {
    match why {
        Reason::Rest => "no es una app",
        Reason::Aegis => "aegis corre ahí",
        Reason::Session => "es parte de la sesión",
        Reason::XServer => "las apps X11 dependen de él",
        Reason::OtherUser => "es de otro usuario",
        Reason::System => "es parte de Windows",
    }
}

/// What closes: how many processes, the ones that use the most memory, and
/// what runs inside in rows of its own.
fn close_dialog(app: &App, inside: &[&App]) -> Dialog {
    const SHOWN: usize = 3;
    let mut lines = Vec::new();
    let n = app.procs.len();
    if n == 1 {
        let text = format!("Es 1 proceso, con {} de memoria.", bytes(app.mem));
        lines.push((text, Role::Fg));
    } else {
        let text = format!("Son {n} procesos. Los que más memoria usan:");
        lines.push((text, Role::Fg));
        let mut procs: Vec<&Proc> = app.procs.iter().collect();
        procs.sort_by_key(|p| (std::cmp::Reverse(p.mem), p.pid));
        for p in procs.iter().take(SHOWN) {
            let text = format!("  {:<24} {:>8}", fit(&p.name, 24), bytes(p.mem));
            lines.push((text, Role::Dim));
        }
    }
    if !inside.is_empty() {
        let names: Vec<&str> = inside.iter().take(SHOWN).map(|a| a.name.as_str()).collect();
        let more = match inside.len() - names.len() {
            0 => String::new(),
            n => format!(" y {n} más"),
        };
        lines.push((String::new(), Role::Fg));
        lines.push(("Dentro corre, y se cerraría también:".into(), Role::Warn));
        lines.push((format!("  {}{more}", names.join(", ")), Role::Warn));
    }
    Dialog::new(format!("¿Cerrar {}?", app.name), lines, "Cerrar")
}

fn force_dialog(app: &App) -> Dialog {
    let count = match app.procs.len() {
        1 => "Se terminará su proceso.".to_string(),
        n => format!("Se terminarán sus {n} procesos."),
    };
    let lines = vec![
        ("Se le pidió que cerrara y no responde.".into(), Role::Fg),
        (count, Role::Fg),
        ("Lo que no haya guardado se pierde.".into(), Role::Warn),
    ];
    Dialog::new(
        format!("¿Forzar el cierre de {}?", app.name),
        lines,
        "Forzar",
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Undo {
    Search,
    Open,
    Filter,
    Nothing,
}

/// A column: its title, its width, and its text for a row.
struct Column {
    title: &'static str,
    w: i32,
    text: fn(&Row, &Sample) -> String,
    role: Role,
}

const fn column(
    title: &'static str,
    w: i32,
    role: Role,
    text: fn(&Row, &Sample) -> String,
) -> Column {
    Column {
        title,
        w,
        text,
        role,
    }
}

const CPU: Column = column("CPU %", 8, Role::Ok, |r, _| tenths(r.cpu()));
const GPU: Column = column("GPU %", 8, Role::Ok, |r, _| tenths(r.gpu()));
const RAM: Column = column("RAM aprox.", 12, Role::Highlight, |r, _| bytes(r.mem()));
const VRAM: Column = column("VRAM aprox.", 13, Role::Highlight, |r, _| bytes(r.vram()));
const COUNT: Column = column("Procesos", 10, Role::Fg, |r, _| {
    match (r.proc, &r.app.key) {
        (Some(_), _) => String::new(),
        (_, Key::Rest) => DASH.into(),
        _ => r.app.procs.len().to_string(),
    }
});
const TIME: Column = column("Tiempo CPU", 14, Role::Fg, |r, _| {
    r.time().map_or(DASH.into(), duration)
});
const ENGINE: Column = column("Motor", 10, Role::Fg, |r, _| {
    let name = r.engine().map(|e| match e {
        Engine::Graphics => "3D",
        Engine::Compute => "cómputo",
        Engine::Video => "vídeo",
        Engine::Copy => "copia",
    });
    // without an engine: it does nothing, or nobody can tell
    name.unwrap_or(if r.gpu() == Some(0.0) { "" } else { DASH })
        .into()
});
const SHARE: Column = column("% del total", 13, Role::Fg, |r, s| {
    tenths(percent(r.mem(), s.ram.total))
});
const READ: Column = column("Leído/s", 12, Role::Info, |r, _| {
    r.io().map_or(DASH.into(), |d| rate(d.read))
});
const WRITTEN: Column = column("Escrito/s", 12, Role::Info, |r, _| {
    r.io().map_or(DASH.into(), |d| rate(d.written))
});

fn columns(f: Filter) -> [Option<Column>; 3] {
    match f {
        Filter::None => [Some(CPU), Some(RAM), Some(GPU)],
        Filter::Cpu => [Some(CPU), Some(COUNT), Some(TIME)],
        Filter::Gpu => [Some(GPU), Some(VRAM), Some(ENGINE)],
        Filter::Ram => [Some(RAM), Some(SHARE), Some(COUNT)],
        Filter::Disk => [Some(READ), Some(WRITTEN), None],
    }
}

fn tenths(v: Option<f64>) -> String {
    v.map_or(DASH.into(), |v| format!("{v:.1}"))
}

fn bytes(b: Option<u64>) -> String {
    b.map_or(DASH.into(), size)
}

/// `3.5 GB`, `141 MB`: powers of 1024 under the short names, as Windows and
/// everybody's RAM do. The whole app says it this way.
pub(super) fn size(b: u64) -> String {
    const MIB: f64 = (1 << 20) as f64;
    let mib = b as f64 / MIB;
    if mib < 1000.0 {
        format!("{mib:.0} MB")
    } else {
        format!("{} GB", gib(b))
    }
}

/// `0`, `12 kB/s`, `3.4 MB/s`.
fn rate(per_s: f64) -> String {
    match per_s {
        v if v < 500.0 => "0".into(),
        v if v < 1e6 => format!("{:.0} kB/s", v / 1e3),
        v if v < 1e9 => format!("{:.1} MB/s", v / 1e6),
        v => format!("{:.2} GB/s", v / 1e9),
    }
}

/// `12 s`, `4 min 5 s`, `3 h 20 min`.
fn duration(s: f64) -> String {
    let s = s as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// One channel: its series, now and at its highest, and the top of both.
struct Scale {
    series: Series,
    role: Role,
    top: f64,
    now: Option<f64>,
    peak: Option<f64>,
}

struct Painter<'a> {
    c: Canvas<'a>,
    roles: Roles,
    area: Rect,
    hw: &'a Hardware,
    now: i64,
    /// Seconds since the hardware last answered, when that is too long ago.
    old: Option<i64>,
    layout: Layout,
}

impl Painter<'_> {
    fn st(&self, r: Role) -> Style {
        Style::default().fg(self.roles.get(r))
    }

    fn text(&mut self, x: i32, y: i32, s: &str, r: Role) -> i32 {
        let st = self.st(r);
        self.c.text(x, y, s, st);
        x + s.chars().count() as i32
    }

    fn text_b(&mut self, x: i32, y: i32, s: &str, r: Role) -> i32 {
        let st = self.st(r).add_modifier(Modifier::BOLD);
        self.c.text(x, y, s, st);
        x + s.chars().count() as i32
    }

    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(
            self.area.x + x as u16,
            self.area.y + y as u16,
            w.max(0) as u16,
            h as u16,
        )
    }

    /// A value's role; dimmed when the reading is old or missing.
    fn fresh(&self, text: &str, r: Role) -> Role {
        if self.old.is_some() || text == DASH {
            Role::Dim
        } else {
            r
        }
    }

    fn frame(&mut self, w: i32, h: i32, clock: &str) {
        let border = self.st(Role::Border);
        self.c.boxed(0, 0, w, h, Line::Round, border);
        self.text_b(2, 0, " aegis ", Role::Accent);
        let right = format!(" {clock} ");
        self.text(w - 2 - right.chars().count() as i32, 0, &right, Role::Dim);
    }

    /// A section of the screen.
    fn panel(&mut self, at: (i32, i32, i32, i32)) {
        let (inner, outer) = (self.roles.layer(1), self.roles.layer(0));
        panel::draw(&mut self.c, at, inner, outer);
    }

    /// Text that ends before the column `end`.
    fn right(&mut self, end: i32, y: i32, s: &str, r: Role) {
        self.text(end - s.chars().count() as i32, y, s, r);
    }

    /// The four channels, `h` rows tall; returns `h`. Each one: its value,
    /// two lines about it, and its drawing.
    fn channels(&mut self, s: &System, w: i32, h: i32) -> i32 {
        let empty = Sample::default();
        let hw = self.hw;
        let last = hw.last.as_ref().unwrap_or(&empty);
        let (io, gpu) = (last.disk_io, &last.gpu);
        let moved = |v: Option<f64>| v.map_or(DASH.into(), rate);
        let temp = |t: Option<f64>| (show(t, "°C"), t.map_or(Role::Dim, |t| heat(t, false)));
        let load = |v: Option<f64>| (show(v, "%"), Role::Ok);
        let memory = |used, total| (of_total(used, total), Role::Highlight);
        let ram = percent(last.ram.used, last.ram.total);
        let count: usize = s.apps.iter().flatten().map(|a| a.procs.len()).sum();
        let procs = match count {
            0 => String::new(),
            n => format!("{n} procesos"),
        };

        let bw = (w - 2) / 4;
        for (i, &filter) in (0..).zip(&Filter::ALL[1..]) {
            let x = 1 + i * bw;
            // the last one takes what does not divide evenly
            let bw = if i == 3 { w - 1 - x } else { bw };
            let on = filter == s.filter;
            if on {
                let (box_, outer) = (self.roles.chosen_box(), self.roles.layer(0));
                panel::rimmed(&mut self.c, (x, 1, bw, h), box_, outer);
            } else {
                self.panel((x, 1, bw, h));
            }
            let rect = self.rect(x, 1, bw, h);
            self.layout.boxes.push((rect, filter));

            let (ix, iw) = (x + 2, bw - 4);
            let end = ix + iw;
            let (value, side, about) = match filter {
                Filter::Gpu => (
                    load(gpu.load),
                    temp(gpu.edge),
                    memory(gpu.vram_used, gpu.vram_total),
                ),
                Filter::Ram => (
                    (show(ram, "%"), Role::Highlight),
                    (
                        last.ram
                            .swap
                            .map_or(String::new(), |b| format!("swap {}", gib(b))),
                        Role::Dim,
                    ),
                    memory(last.ram.used, last.ram.total),
                ),
                Filter::Disk => (
                    (String::new(), Role::Dim),
                    (
                        last.space.map_or(String::new(), |v| {
                            format!("{:.0} GB libres", v.available as f64 / GIB)
                        }),
                        Role::Fg,
                    ),
                    (format!("lee {}", moved(io.map(|d| d.read))), Role::Info),
                ),
                Filter::None | Filter::Cpu => (
                    load(last.cpu.load),
                    temp(last.cpu.temp),
                    (procs.clone(), Role::Dim),
                ),
            };
            let name = if on { Role::Accent } else { Role::Fg };
            let vx = self.text_b(ix, 2, filter.name(), name) + 1;
            let vx = self.text_b(vx, 2, &value.0, self.fresh(&value.0, value.1));
            if vx + (side.0.chars().count() as i32) < end {
                self.right(end, 2, &side.0, self.fresh(&side.0, side.1));
            }
            self.text(ix, 3, &about.0, self.fresh(&about.0, about.1));

            let scale = self.scale(filter, last);
            let ground = if on {
                self.roles.chosen_box().1
            } else {
                self.roles.layer(1)
            };
            let at = (ix, 4, iw, h - 5);
            self.drawing(filter, &scale, (at, ground), s.rise.k());

            let most = match (filter, scale.peak) {
                (_, None) => String::new(),
                (Filter::Disk, Some(v)) => format!("máx {}", rate(v)),
                (_, Some(v)) => format!("máx {:.0} %", 100.0 * v / scale.top),
            };
            let foot = if filter == Filter::Disk {
                let written = format!("escribe {}", moved(io.map(|d| d.written)));
                self.text(ix, h - 1, &written, self.fresh(&written, Role::Info));
                Some(most).filter(|m| (written.len() + m.len()) < iw as usize)
            } else {
                let long = format!("{most} en 10 min");
                let fits = !most.is_empty() && long.chars().count() <= iw as usize;
                Some(if fits { long } else { most })
            };
            if let Some(foot) = foot {
                self.right(end, h - 1, &foot, Role::Dim);
            }
        }
        h
    }

    /// A channel in its own way: the CPU's line and the GPU's lamps are the
    /// ones of Sensors, the memory is a field that fills, and the disk a wave,
    /// up by what it reads and down by what it writes. `k` of its height.
    fn drawing(&mut self, f: Filter, s: &Scale, (at, ground): (sensors::Place, Color), k: f64) {
        let (x, y, w, h) = at;
        let ink = self.roles.get(if self.old.is_some() {
            Role::Dim
        } else {
            s.role
        });
        let curve = |series, n| {
            let points = self.hw.history.series(series);
            let span = hw::KEPT as f64 * hw::EVERY;
            hw::peaks(points, self.now, span, n as usize, hw::MAX_GAP)
                .into_iter()
                .map(|v| v.map(|v| v / s.top * k))
                .collect::<Vec<_>>()
        };
        let lit =
            |v: Vec<Option<f64>>| -> Curve { v.into_iter().map(|v| v.map(|v| (v, ink))).collect() };
        match f {
            Filter::None | Filter::Cpu => {
                let points = lit(curve(s.series, 2 * w));
                draw_trace(&mut self.c, self.roles, ground, at, &points, None);
            }
            Filter::Gpu => {
                let values = lit(curve(s.series, w));
                draw_lamps(&mut self.c, self.roles, ground, at, &values);
            }
            Filter::Ram => {
                let share = s.now.map_or(0.0, |v| v / s.top * k);
                let style = |c| Style::default().fg(c);
                let ink = (('●', style(ink)), ('·', self.st(Role::Off)));
                leds::field(&mut self.c, at, share, ink);
            }
            Filter::Disk => {
                let (up, down) = (curve(Series::DiskRead, w), curve(Series::DiskWritten, w));
                let both: Vec<_> = up.into_iter().zip(down).map(|(a, b)| a.zip(b)).collect();
                strokes::draw(&mut self.c, (x, y, h), &both, ink, scope::in_window());
            }
        }
    }

    /// What a channel's drawing shows, and how much is all of it.
    fn scale(&self, f: Filter, last: &Sample) -> Scale {
        let (series, top, role) = match f {
            Filter::None | Filter::Cpu => (Series::CpuLoad, Some(100.0), Role::Ok),
            Filter::Gpu => (Series::GpuLoad, Some(100.0), Role::Ok),
            Filter::Ram => {
                let all = last.ram.total.filter(|&b| b > 0).map(|b| b as f64);
                (Series::Ram, all, Role::Highlight)
            }
            Filter::Disk => (Series::DiskRead, None, Role::Info),
        };
        let values = || self.hw.history.series(series);
        // the disk's two ways share a scale
        let other = (f == Filter::Disk).then(|| self.hw.history.series(Series::DiskWritten));
        let all = values().chain(other.into_iter().flatten());
        let peak = all.filter_map(|p| p.1).reduce(f64::max);
        let now = values().last().and_then(|p| p.1);
        // no disk says how fast it can be: these minutes' most
        let top = top.or((f == Filter::Disk).then(|| peak.unwrap_or(0.0).max(10e6)));
        Scale {
            series,
            role,
            top: top.unwrap_or(f64::MAX),
            now: now.filter(|_| top.is_some()),
            peak: peak.filter(|_| top.is_some()),
        }
    }

    /// The boxes in one line, where they do not fit; returns its height.
    fn summary(&mut self, s: &System, w: i32) -> i32 {
        let empty = Sample::default();
        let hw = self.hw;
        let last = hw.last.as_ref().unwrap_or(&empty);
        let degrees = |t: Option<f64>| t.map_or(DASH.into(), |t| format!("{t:.0}°"));
        let cpu = format!("{} {}", show(last.cpu.load, "%"), degrees(last.cpu.temp));
        let gpu = format!("{} {}", show(last.gpu.load, "%"), degrees(last.gpu.edge));
        let ram = show(percent(last.ram.used, last.ram.total), "%");
        let free = last.space.map_or(DASH.into(), |v| size(v.available));
        let values = [
            (cpu, Role::Ok),
            (gpu, Role::Ok),
            (ram, Role::Highlight),
            (free, Role::Info),
        ];
        // columns of a fixed width, so a longer number moves nothing
        let cw = (w - 4) / 4;
        for (i, (filter, (value, role))) in (0..).zip(Filter::ALL[1..].iter().zip(values)) {
            let x = 2 + i * cw;
            let on = *filter == s.filter;
            let mut name = self.st(if on { Role::Accent } else { Role::Dim });
            if on {
                name = name.add_modifier(Modifier::BOLD | Modifier::REVERSED);
            }
            self.c.text(x, 1, filter.name(), name);
            let vx = x + filter.name().chars().count() as i32 + 1;
            let role = self.fresh(&value, role);
            self.text(vx, 1, &value, role);
            let rect = self.rect(x, 1, cw, 1);
            self.layout.boxes.push((rect, *filter));
        }
        1
    }

    /// What the list is, how old when it is, and the search.
    fn title(&mut self, s: &System, rows: &[Row], y: i32, w: i32) {
        let (text, role) = if s.typing {
            // the end of a long one, where it is being written
            let text = s.search.text();
            let n = text.chars().count();
            let tail: String = text.chars().skip(n.saturating_sub(20)).collect();
            (format!("/ {tail}▏"), Role::Accent)
        } else if s.search.is_empty() {
            ("/ buscar".into(), Role::Dim)
        } else {
            (format!("/ {}", fit(s.search.text(), 20)), Role::Accent)
        };
        let n = text.chars().count() as i32;
        let x = 1 + w - n; // over the last column's end
        self.text(x, y, &text, role);
        self.layout.search = Some(self.rect(x, y, n, 1));
        if let Some(age) = self.old {
            let text = format!("no responde · último dato hace {age} s");
            self.text(TITLE_X, y, &text, Role::Warn);
        } else if let Some(n) = &s.notice {
            self.text(TITLE_X, y, &fit(&n.text, (x - 5).max(0) as usize), n.role);
        } else if s.waiting() {
            self.text(TITLE_X, y, "leyendo los procesos…", Role::Dim);
        } else {
            let steps = s.closing.iter().rfind(|c| !c.stuck);
            if let Some(c) = steps
                && x < STEPS_BESIDE
            {
                self.steps(c, TITLE_X, y, x - 2);
                return;
            }
            let end = self.text_b(TITLE_X, y, "Apps", Role::Fg);
            let apps = rows.iter().filter(|r| r.proc.is_none());
            let n = apps.filter(|r| r.app.key != Key::Rest).count();
            let by = match s.filter {
                Filter::Disk => "disco",
                f => f.name(),
            };
            let end = self.text(end, y, &format!(" por {by} · {n}"), Role::Dim);
            if let Some(c) = steps {
                self.steps(c, end + 4, y, x - 2);
            }
        }
    }

    /// Where the closing of an app is: `✓` done, `▶` now, `·` to come.
    fn steps(&mut self, c: &Closing, x: i32, y: i32, end: i32) {
        const REST: &str = "✓ forzar ── ▶ esperar ── · cerrada";
        let room = end - x - 1 - REST.chars().count() as i32;
        let x = self.text_b(x, y, &fit(&c.name, room.max(0) as usize), Role::Fg) + 1;
        let first = if c.force { "✓ forzar" } else { "✓ pedir" };
        let x = self.text(x, y, first, Role::Ok);
        let x = self.text(x, y, " ── ", Role::Off);
        let x = self.text_b(x, y, "▶ esperar", Role::Info);
        self.text(x, y, " ── · cerrada", Role::Dim);
    }

    /// The columns' titles at `y`, and under them the rows that fit in
    /// `room`, the selected one always among them. The state has a column of
    /// its own when `board`, and goes after the name otherwise.
    fn list(&mut self, s: &System, rows: &[Row], y: i32, w: i32, room: i32, board: bool) {
        let empty = Sample::default();
        let hw = self.hw;
        let last = hw.last.as_ref().unwrap_or(&empty);
        let mut columns: Vec<Column> = columns(s.filter).into_iter().flatten().collect();
        let state_w = if board { STATE_W } else { 0 };
        let more = (w - LIST_W).max(0) / (columns.len() as i32 + 1);
        columns.iter_mut().for_each(|c| c.w += more);
        let state_w = state_w + if board { more } else { 0 };
        let name_w = w - state_w - columns.iter().map(|c| c.w).sum::<i32>();
        let state_x = 2 + name_w;
        let numbers = state_x + state_w;
        if board {
            self.text(state_x, y, "Estado", Role::Dim);
        }
        self.text(3, y, "App", Role::Dim);
        let mut end = numbers;
        for (i, c) in columns.iter().enumerate() {
            end += c.w;
            let x = end - 1 - c.title.chars().count() as i32;
            // the first is what orders the list
            let role = if i == 0 { Role::Fg } else { Role::Dim };
            self.text(x, y, c.title, role);
        }

        // "otros" keeps the last line, however long the list is.
        let room = room.max(0) as usize;
        let pinned = rows.last().is_some_and(|r| r.app.key == Key::Rest);
        let long = rows.len() - usize::from(pinned);
        let page = room.saturating_sub(usize::from(pinned));
        self.layout.page = page;
        let at = s.index(rows);
        s.at.set(at);
        let end = long.saturating_sub(page);
        let top = match s.top.get().min(end) {
            _ if at >= long => end, // past them all, on "otros"
            top => top.min(at).max((at + 1).saturating_sub(page)),
        };
        s.top.set(top);
        let shown = (top..long).take(page);
        let rest = pinned.then_some(long).filter(|_| room > 0);
        for (line, i) in (0..).zip(shown.chain(rest)) {
            let row = &rows[i];
            let ry = y + 1 + line;
            let on = i == at;
            let rest = i == long;
            let name = match row.proc {
                Some(p) => format!("  {} {}", p.pid, p.name),
                None => row.app.name.clone(),
            };
            let role = if rest || row.proc.is_some() {
                Role::Dim
            } else {
                Role::Fg
            };
            let state = row.proc.is_none().then(|| s.state(row.app));
            // where there is no column, only what is not as always
            let beside = state.filter(|s| !board && matches!(s, State::Closing | State::Stuck));
            let beside = beside.map_or(String::new(), |s| format!(" · {}", s.name()));
            let left = name_w - 2 - beside.chars().count() as i32;
            let name = fit(&name, left.max(0) as usize);
            if on {
                let st = Style::default().bg(self.roles.chosen());
                self.c.fill(2, ry, w, 1, ' ', st);
                self.text_b(2, ry, "►", Role::Accent);
                self.text_b(1 + w, ry, "◄", Role::Accent);
            }
            self.cell(3, ry, &name, role, on);
            let look = state.map_or(Role::Dim, |s| s.look().2);
            self.text(3 + name.chars().count() as i32, ry, &beside, look);
            if let Some(state) = state.filter(|_| board) {
                let (light, color, text) = state.look();
                let x = self.text(state_x, ry, light, color) + 1;
                let turned = s.turned.as_ref().filter(|t| t.0 == row.app.key);
                let name = match turned {
                    Some((_, was)) => flip::text(was.name(), state.name(), s.turning.k()),
                    None => state.name().into(),
                };
                self.text(x, ry, &name, text);
            }
            let mut end = numbers;
            for (k, c) in columns.iter().enumerate() {
                end += c.w;
                let text = (c.text)(row, last);
                let idle = matches!(text.as_str(), "0.0" | "0" | "0 MB" | DASH);
                let role = match () {
                    _ if idle => Role::Off,
                    _ if rest || self.old.is_some() => Role::Dim,
                    _ if k == 0 || row.proc.is_none() => c.role,
                    _ => Role::Dim,
                };
                let n = text.chars().count() as i32;
                let mut x = end - 1 - n;
                // a process's figures go in as its name does, but for the last
                // column, which has the edge beside it
                if let Some(next) = columns.get(k + 1).filter(|_| row.proc.is_some()) {
                    let beside = (next.text)(row, last).chars().count() as i32;
                    let room = next.w - 1 - beside; // up to the next figure
                    x += (room - 1).clamp(0, 2);
                }
                self.cell(x, ry, &text, role, on);
            }
            let rect = self.rect(2, ry, w, 1);
            self.layout.rows.push((rect, row.place()));
        }
        if rows.is_empty() && !s.waiting() {
            self.text(3, y + 1, "ninguna app con ese nombre", Role::Dim);
        }
    }

    /// Text of a row; in the selection's colour when it is the selected one.
    fn cell(&mut self, x: i32, y: i32, text: &str, role: Role, on: bool) {
        let st = if on {
            self.st(Role::Accent).add_modifier(Modifier::BOLD)
        } else {
            self.st(role)
        };
        self.c.text(x, y, text, st);
    }

    /// The bottom edge: the keys, with what Esc would do now, and which rows
    /// show when they do not all fit.
    fn keys(&mut self, s: &System, w: i32, h: i32) {
        let esc = match s.undoes() {
            Undo::Search => "esc borrar búsqueda",
            Undo::Open => "esc plegar",
            Undo::Filter => "esc quitar filtro",
            Undo::Nothing => "esc inicio",
        };
        let options = if s.menu.is_some() {
            vec![" ↑↓ elegir · ⏎ aceptar · esc cerrar el menú ".to_string()]
        } else if s.asking() {
            vec![" ←→ elegir · ⏎ aceptar · esc no cerrar ".to_string()]
        } else if s.typing {
            vec![format!(" ⏎ aceptar · ↑↓ elegir · {esc} ")]
        } else {
            let enter = match s.undoes() {
                Undo::Open => "",
                _ => "⏎ desplegar · ",
            };
            vec![
                format!(
                    " ←→ filtrar · ↑↓ elegir · {enter}x cerrar · / buscar · r leer · {esc} · q salir "
                ),
                format!(" ←→ filtrar · {enter}x cerrar · / buscar · {esc} · q salir "),
                format!(" ←→ filtrar · x cerrar · / buscar · {esc} "),
                format!(" x cerrar · / buscar · {esc} "),
            ]
        };
        let rows = s.rows();
        let long = rows.iter().filter(|r| r.app.key != Key::Rest).count();
        let (top, page) = (s.top.get(), self.layout.page);
        let shown = if long > page && page > 0 {
            format!(" {}–{} de {long} ", top + 1, (top + page).min(long))
        } else {
            String::new()
        };
        let n = shown.chars().count() as i32;
        self.text(w - 2 - n, h - 1, &shown, Role::Dim);
        let fits = |t: &&String| (t.chars().count() as i32) <= w - 4 - n;
        if let Some(text) = options.iter().find(fits) {
            self.text(2, h - 1, text, Role::Dim);
            let close = text.find("x cerrar").map(|at| {
                let x = 2 + text[..at].chars().count() as i32;
                self.rect(x, h - 1, "x cerrar".chars().count() as i32, 1)
            });
            self.layout.close = close.filter(|_| !s.typing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_short() {
        assert_eq!(size(141 << 20), "141 MB");
        assert_eq!(size(3578 << 20), "3.5 GB");
        assert_eq!(size(1010 << 20), "1.0 GB");
        assert_eq!(rate(0.0), "0");
        assert_eq!(rate(12_300.0), "12 kB/s");
        assert_eq!(rate(3.44e6), "3.4 MB/s");
        assert_eq!(duration(12.9), "12 s");
        assert_eq!(duration(245.0), "4 min 5 s");
        assert_eq!(duration(12_000.0), "3 h 20 min");
        assert_eq!(fit("gpu-screen-recorder", 10), "gpu-scree…");
    }
}
