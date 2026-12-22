//! Home: the eye and the four screens it leads to, each with one live
//! figure. The eye looks at whatever was used last, the mouse or the
//! selection, and after `REST` seconds without either it goes back to its
//! resting look.
//!
//! Three sizes: the eye between the destinations (from `BIG`), a list under a
//! small eye, and the list alone. Home has no tab bar: it is where the tabs
//! lead from.
//!
//! The first time a window shows it, the eye wakes: it opens, looks at each
//! destination and rests, in `WAKING` seconds. Any key, click or turn of the
//! wheel ends that and does what it always does.

use crate::app::{FrameCtx, Now};
use crate::modules::{disk, sensors};
use crate::screen::Tab;
use crate::theme::{Role, Roles};
use crate::ui::eye::{self, Gaze, Look};
use crate::ui::kit::{Canvas, Line};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::RefCell;

/// Smallest Home drawn; under it the app refuses.
pub const MIN_W: u16 = 30;
pub const MIN_H: u16 = 8;
/// From here the eye sits between the destinations.
pub const BIG: (u16, u16) = (84, 24);
/// The largest eye, in cells: bigger, it dwarfs the boxes beside it.
pub const EYE_MAX: (i32, i32) = (60, 16);
/// Seconds without the mouse or the arrows before the eye rests.
pub const REST: f64 = 3.0;

/// Seconds the eye takes to wake, looks included.
pub const WAKING: f64 = 1.9;
/// When its lids start to part and when they are open: the window needs a
/// moment to appear.
const LIDS: (f64, f64) = (0.15, 0.50);
/// When it looks at the first destination, and for how long at each.
const FIRST_LOOK: f64 = 0.40;
const LOOK: f64 = 0.31;

/// The destinations, in the order of their digits: a 2×2 grid when big,
/// left to right and top to bottom.
pub const DESTS: [Tab; 4] = [Tab::Energy, Tab::System, Tab::Sensors, Tab::Disk];

/// What a key or the mouse did on Home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    /// Not Home's: the global keys get it.
    Ignored,
    /// Used; nothing changed on screen (the eye may still move).
    None,
    Redraw,
    Open(Tab),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The eye between the destinations.
    Big,
    /// A list, with a small eye when there is room.
    List,
    Refuse,
}

pub fn kind(w: u16, h: u16) -> Kind {
    if w >= BIG.0 && h >= BIG.1 {
        Kind::Big
    } else if w >= MIN_W && h >= MIN_H {
        Kind::List
    } else {
        Kind::Refuse
    }
}

/// What Home tells of each destination: only values fresh enough to be
/// called current.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    /// What the PC draws.
    pub now: Option<Now>,
    /// The CPU's load, in %.
    pub cpu: Option<f64>,
    /// The GPU's temperature, in °C.
    pub gpu: Option<f64>,
    /// How full the disk is, in %.
    pub disk: Option<f64>,
}

/// Where the last frame put things, for the mouse and the look.
#[derive(Clone, Debug, Default, PartialEq)]
struct Layout {
    kind: Option<Kind>,
    area: Rect,
    /// The eye's centre, in cells.
    eye: (f64, f64),
    dests: Vec<(Rect, usize)>,
    /// The figures it drew.
    figures: Vec<Figure>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Wake {
    /// Shut, until someone sees it.
    Asleep,
    /// Waking since this clock time.
    Since(f64),
    #[default]
    Awake,
}

#[derive(Clone, Debug, Default)]
pub struct Home {
    /// Index into `DESTS`.
    pub sel: usize,
    pub gaze: Gaze,
    /// Clock time of the last arrow or mouse move.
    last_input: f64,
    /// Clock time of the last step of the gaze.
    last_step: f64,
    wake: Wake,
    /// How open the eye was at the last step, while it wakes.
    open: f64,
    layout: RefCell<Layout>,
}

impl Home {
    /// Shuts the eye: it wakes the first time it is seen (`animate`).
    pub fn sleep(&mut self) {
        self.wake = Wake::Asleep;
        self.open = 0.0;
    }

    pub fn asleep(&self) -> bool {
        self.wake == Wake::Asleep
    }

    /// Ends the waking, for a key or a click; whether there was one.
    pub fn rouse(&mut self) -> bool {
        let was = std::mem::take(&mut self.wake) != Wake::Awake;
        if was {
            self.gaze.aim(Look::default().gaze);
        }
        was
    }

    /// The destination the waking eye looks at, at `s` seconds of it. When
    /// big it goes round them, so that no look crosses the whole screen.
    fn glance(&self, s: f64) -> Option<usize> {
        let big = self.layout.borrow().kind == Some(Kind::Big);
        let order = if big { [0, 1, 3, 2] } else { [0, 1, 2, 3] };
        let i = ((s - FIRST_LOOK) / LOOK).floor();
        (i >= 0.0).then(|| order.get(i as usize).copied()).flatten()
    }

    /// One step of the waking, begun at `from`.
    fn waking(&mut self, from: f64, t: f64) {
        let s = t - from;
        if s >= WAKING {
            self.rouse();
            self.gaze.at = self.gaze.target;
            return;
        }
        let k = ((s - LIDS.0) / (LIDS.1 - LIDS.0)).clamp(0.0, 1.0);
        self.open = k * k * (3.0 - 2.0 * k);
        let target = match self.glance(s) {
            Some(i) => self.toward_dest(i),
            None => Look::default().gaze,
        };
        self.gaze.aim(target);
        let dt = (t - self.last_step).clamp(0.0, 0.1);
        self.last_step = t;
        self.gaze.step(dt);
    }

    /// The arrows and the wheel move the selection, Enter opens it. `t` is
    /// the app's animation clock, in seconds.
    pub fn on_key(&mut self, code: KeyCode, t: f64) -> Go {
        let big = self.layout.borrow().kind == Some(Kind::Big);
        let sel = self.sel;
        let next = match code {
            // a 2×2 grid: across a row, or between the rows
            KeyCode::Left | KeyCode::Right if big => sel ^ 1,
            KeyCode::Up | KeyCode::Down if big => sel ^ 2,
            KeyCode::Left | KeyCode::Up => (sel + 3) % 4,
            KeyCode::Right | KeyCode::Down => (sel + 1) % 4,
            KeyCode::Enter => return self.open(sel),
            _ => return Go::Ignored,
        };
        self.select(next, t)
    }

    /// The wheel walks the destinations in order.
    pub fn on_wheel(&mut self, down: bool, t: f64) -> Go {
        let next = if down {
            (self.sel + 1) % 4
        } else {
            (self.sel + 3) % 4
        };
        self.select(next, t)
    }

    fn select(&mut self, i: usize, t: f64) -> Go {
        self.sel = i;
        self.input(t);
        let target = self.toward_dest(i);
        self.gaze.aim(target);
        Go::Redraw
    }

    fn open(&self, i: usize) -> Go {
        let tab = DESTS[i];
        if tab.available() {
            Go::Open(tab)
        } else {
            Go::None
        }
    }

    /// A click on a destination selects it and, if it exists, opens it.
    pub fn on_click(&mut self, col: u16, row: u16, t: f64) -> Go {
        let hit = self
            .layout
            .borrow()
            .dests
            .iter()
            .find(|(r, _)| r.contains(Position::new(col, row)))
            .map(|&(_, i)| i);
        match hit {
            Some(i) => match self.open(i) {
                Go::Open(tab) => Go::Open(tab),
                _ => self.select(i, t),
            },
            None => Go::None,
        }
    }

    /// The pointer moved to another cell: the eye follows it.
    /// Not while it wakes: a window may open under the pointer.
    pub fn on_motion(&mut self, col: u16, row: u16, t: f64) {
        if self.wake != Wake::Awake {
            return;
        }
        self.input(t);
        let target = self.toward(f64::from(col) + 0.5, f64::from(row) + 0.5);
        self.gaze.aim(target);
    }

    fn input(&mut self, t: f64) {
        if !self.gaze.moving() {
            self.last_step = t;
        }
        self.last_input = t;
    }

    /// The look toward a cell, from the eye's centre: the eye's width and
    /// height are far smaller than the screen's, so it reaches its edge well
    /// before the pointer reaches the screen's.
    fn toward(&self, x: f64, y: f64) -> (f64, f64) {
        let l = self.layout.borrow();
        let (w, h) = (
            f64::from(l.area.width).max(1.0),
            f64::from(l.area.height).max(1.0),
        );
        let gx = (x - l.eye.0) / (w * 0.3);
        let gy = (y - l.eye.1) / (h * 0.3);
        (gx.clamp(-1.0, 1.0), gy.clamp(-1.0, 1.0))
    }

    fn toward_dest(&self, i: usize) -> (f64, f64) {
        let rect = self
            .layout
            .borrow()
            .dests
            .iter()
            .find(|d| d.1 == i)
            .map(|d| d.0);
        match rect {
            Some(r) => self.toward(
                f64::from(r.x) + f64::from(r.width) / 2.0,
                f64::from(r.y) + f64::from(r.height) / 2.0,
            ),
            None => (0.0, 0.0),
        }
    }

    /// Seconds until the eye needs a frame, from clock time `t`: soon while
    /// it moves, when it is due to rest, never while it is still.
    pub fn wait(&self, t: f64) -> Option<f64> {
        if self.asleep() {
            return Some(0.0);
        }
        if self.gaze.moving() || self.wake != Wake::Awake {
            let next = self.last_step + 1.0 / f64::from(Gaze::MAX_FPS);
            return Some((next - t).max(0.0));
        }
        let resting = self.gaze.target == Look::default().gaze;
        (!resting).then(|| (self.last_input + REST - t).max(0.0))
    }

    /// Moves the eye to clock time `t`; whether it moved.
    pub fn animate(&mut self, t: f64) -> bool {
        match self.wake {
            Wake::Awake => {}
            Wake::Asleep => {
                self.wake = Wake::Since(t);
                self.last_step = t;
                return true;
            }
            Wake::Since(from) => {
                self.waking(from, t);
                return true;
            }
        }
        if t - self.last_input >= REST && self.gaze.target != Look::default().gaze {
            if !self.gaze.moving() {
                self.last_step = t; // a still eye starts from now
            }
            self.gaze.aim(Look::default().gaze);
        }
        let dt = (t - self.last_step).clamp(0.0, 0.1);
        self.last_step = t;
        self.gaze.step(dt)
    }

    /// Whether `facts` read differently from what is on screen.
    pub fn outdated(&self, facts: &Facts) -> bool {
        self.layout.borrow().figures != figures(facts)
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx, facts: &Facts) {
        let mut layout = Layout {
            kind: Some(kind(area.width, area.height)),
            area,
            ..Layout::default()
        };
        let roles = ctx.theme.roles();
        let mut p = Painter {
            c: Canvas::new(f.buffer_mut(), area),
            roles,
            origin: (area.x, area.y),
        };
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        p.frame(w, h, &crate::modules::energy::live::clock(ctx));
        let figures = figures(facts);
        let look = Look {
            gaze: self.gaze.at,
            open: match self.wake {
                Wake::Awake => 1.0,
                _ => self.open,
            },
        };
        let seen = match self.wake {
            Wake::Since(from) => self.glance(self.last_step - from),
            _ => None,
        };
        match layout.kind {
            Some(Kind::Big) => p.big(w, h, (self.sel, seen), &figures, look, &mut layout),
            Some(Kind::List) => p.list(w, h, (self.sel, seen), &figures, look, &mut layout),
            _ => {}
        }
        layout.figures = figures.into();
        *self.layout.borrow_mut() = layout;
    }
}

/// A destination's figure: its text and role, and what it measures.
#[derive(Clone, Debug, PartialEq)]
struct Figure {
    value: String,
    role: Role,
    what: &'static str,
}

fn figures(facts: &Facts) -> [Figure; 4] {
    let figure = |tab: Tab, what, value: Option<(String, Role)>| {
        let (value, role) = value.unwrap_or(("—".into(), Role::Dim));
        Figure {
            value,
            // a screen that does not exist yet stays dimmed, figure and all
            role: if tab.available() { role } else { Role::Off },
            what,
        }
    };
    let watts = |n: Now| {
        let text = crate::modules::energy::panel::watts(Some(n.watts));
        (text, n.band.role())
    };
    let load = |l: f64| (format!("{l:.0} %"), Role::Ok);
    let used = |p: f64| (format!("{p:.0} %"), disk::full(p));
    let temp = |t: f64| (format!("{t:.0} °C"), sensors::heat(t, false));
    [
        figure(Tab::Energy, "ahora", facts.now.map(watts)),
        figure(Tab::System, "CPU", facts.cpu.map(load)),
        figure(Tab::Sensors, "temp. GPU", facts.gpu.map(temp)),
        figure(Tab::Disk, "usado", facts.disk.map(used)),
    ]
}

/// The selected destination, and the one the waking eye looks at.
type At = (usize, Option<usize>);

struct Painter<'a> {
    c: Canvas<'a>,
    roles: Roles,
    origin: (u16, u16),
}

impl Painter<'_> {
    fn st(&self, r: Role) -> Style {
        Style::default().fg(self.roles.get(r))
    }

    fn text(&mut self, x: i32, y: i32, s: &str, style: Style) {
        self.c.text(x, y, s, style);
    }

    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(
            self.origin.0 + x as u16,
            self.origin.1 + y as u16,
            w as u16,
            h as u16,
        )
    }

    fn frame(&mut self, w: i32, h: i32, clock: &str) {
        let border = self.st(Role::Border);
        self.c.boxed(0, 0, w, h, Line::Round, border);
        let title = self.st(Role::Accent).add_modifier(Modifier::BOLD);
        self.text(2, 0, " aegis ", title);
        let right = format!(" {clock} ");
        let rx = w - 2 - right.chars().count() as i32;
        if rx > 10 {
            let dim = self.st(Role::Dim);
            self.text(rx, 0, &right, dim);
        }
        let long = " ←→↑↓ elegir · ⏎ abrir · 1-4 pantallas · c tema · q salir ";
        let keys = if (long.chars().count() as i32) < w - 4 {
            long
        } else {
            " ←→ · ⏎ · 1-4 · q "
        };
        if (keys.chars().count() as i32) < w - 4 {
            let dim = self.st(Role::Dim);
            self.text(2, h - 1, keys, dim);
        }
    }

    /// The eye in the middle, two destinations on each side.
    fn big(&mut self, w: i32, h: i32, at: At, f: &[Figure; 4], look: Look, l: &mut Layout) {
        // The eye and the boxes are one group, centred: past `EYE_MAX` the
        // eye stops growing and the room around them grows instead.
        let (bw, bh, gap) = (22, 6, 3);
        let ew = (w - 4 - 2 * bw - 2 * gap).min(EYE_MAX.0);
        let eh = (h - 4).min(EYE_MAX.1);
        let xl = (w - 2 * bw - 2 * gap - ew) / 2;
        let (ex, xr) = (xl + bw + gap, xl + bw + 2 * gap + ew);
        let ey = (h - eh) / 2;
        let cy = ey + eh / 2;
        let (yt, yb) = (cy - bh - 1, cy + 1);
        for (i, (x, y)) in [(xl, yt), (xr, yt), (xl, yb), (xr, yb)]
            .into_iter()
            .enumerate()
        {
            self.dest(x, y, bw, bh, i, at, &f[i]);
            l.dests.push((self.rect(x, y, bw, bh), i));
        }
        self.eye(ex, ey, ew, eh, look, l);
    }

    /// One destination's box: its digit and name, its figure, what it is.
    #[allow(clippy::too_many_arguments)]
    fn dest(&mut self, x: i32, y: i32, w: i32, h: i32, i: usize, (sel, seen): At, f: &Figure) {
        let tab = DESTS[i];
        let (line, edge) = if i == sel {
            (Line::Heavy, Role::Highlight)
        } else if seen == Some(i) {
            (Line::Round, Role::Accent)
        } else {
            (Line::Round, Role::Border)
        };
        let edge = self.st(edge);
        self.c.boxed(x, y, w, h, line, edge);
        let on = tab.available();
        let name = format!("{} {}", tab.key(), tab.name());
        let name_st = self.st(if on { Role::Fg } else { Role::Off });
        self.text(x + 2, y + 1, &name, name_st.add_modifier(Modifier::BOLD));
        let value = self.st(f.role).add_modifier(Modifier::BOLD);
        self.text(x + 2, y + 3, &f.value, value);
        let what = match (on, f.value.as_str()) {
            (true, _) => f.what.to_string(),
            (_, "—") => "pronto".into(),
            _ => format!("{} · pronto", f.what),
        };
        let dim = self.st(if on { Role::Dim } else { Role::Off });
        self.text(x + 2, y + 4, &what, dim);
    }

    /// The destinations one per row, under a small eye if it fits.
    fn list(&mut self, w: i32, h: i32, at: At, f: &[Figure; 4], look: Look, l: &mut Layout) {
        let y0 = h - 2 - 4;
        for (i, fig) in f.iter().enumerate() {
            let tab = DESTS[i];
            let y = y0 + i as i32;
            let on = tab.available();
            let mut st = self.st(if on { Role::Fg } else { Role::Off });
            let mark = if i == at.0 {
                st = st.add_modifier(Modifier::REVERSED);
                "›"
            } else if at.1 == Some(i) {
                st = self.st(Role::Accent);
                " "
            } else {
                " "
            };
            let text = format!("{mark} {} {}", tab.key(), tab.name());
            let row_w = w - 4;
            self.c.fill(2, y, row_w, 1, ' ', st);
            self.text(2, y, &text, st);
            let soon = !on && fig.value == "—";
            let value = if soon { "pronto" } else { fig.value.as_str() };
            let vx = 2 + row_w - 1 - value.chars().count() as i32;
            let vst = if i == at.0 { st } else { self.st(fig.role) };
            self.text(vx, y, value, vst);
            l.dests.push((self.rect(2, y, row_w, 1), i));
        }
        self.eye(2, 1, w - 4, y0 - 2, look, l);
    }

    fn eye(&mut self, x: i32, y: i32, w: i32, h: i32, look: Look, l: &mut Layout) {
        // A wide eye: no wider than four times its height, centred.
        let ew = w.min(h * 4);
        let ex = x + (w - ew) / 2;
        l.eye = (
            f64::from(self.origin.0) + f64::from(ex) + f64::from(ew) / 2.0,
            f64::from(self.origin.1) + f64::from(y) + f64::from(h) / 2.0,
        );
        eye::draw(&mut self.c, (ex, y, ew, h), look);
    }
}
