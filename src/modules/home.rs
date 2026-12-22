//! Home: the eye and the four screens it leads to, each with one live
//! figure. The eye looks at whatever was used last, the mouse or the
//! selection, and after `REST` seconds without either it goes back to its
//! resting look.
//!
//! Three sizes: the eye between the destinations (from `BIG`), a list under a
//! small eye, and the list alone. Home has no tab bar: it is where the tabs
//! lead from.
//!
//! The first time a window shows it, the eye wakes, alone on the screen: it
//! opens, light closes on its pupil and the Geass unfolds from a slit in it.
//! With a beat of its wings it flies at whoever looks, until they pass through
//! its pupil. The destinations obey: each opens as a lid does, red as the eyes of
//! those under it, while the eye looks at it. `WAKING` seconds in all; any
//! key, click or turn of the wheel ends that and does what it always does.

use crate::app::{FrameCtx, Now};
use crate::modules::{disk, sensors};
use crate::screen::Tab;
use crate::theme::color::mix;
use crate::theme::{Role, Roles, palette};
use crate::ui::eye::{self, Cast, Gaze, Look};
use crate::ui::kit::{Canvas, Line};
use crate::ui::meter::{self, Level};
use crate::ui::panel;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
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
pub const WAKING: f64 = 2.9;
const WAKING_FPS: f64 = 30.0;
/// When its lids start to part and when they are open: the window needs a
/// moment to appear.
const LIDS: (f64, f64) = (0.15, 0.45);
/// When the Geass lights in the eye, when it leaves it, when it has passed.
const LIGHTS: f64 = 0.42;
const GEASS: (f64, f64) = (1.20, 1.90);
/// When the first destination opens, as the pupil goes by, and the time from
/// each to the next.
const FIRST: f64 = 1.78;
const NEXT: f64 = 0.13;
/// What one takes to open, and then to lose the red.
const OPENING: f64 = 0.28;
const COOLING: f64 = 0.35;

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
    /// Its sigil's, and half that one's width in dots.
    sigil: Option<((f64, f64), f64)>,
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

    /// Whether it is waking, or about to: it needs more frames than a look.
    pub fn waking_up(&self) -> bool {
        self.wake != Wake::Awake
    }

    /// The order in which they open. When big it goes round them, so that no
    /// look crosses the whole screen.
    fn order(&self) -> [usize; 4] {
        match self.layout.borrow().kind {
            Some(Kind::Big) => [0, 1, 3, 2],
            _ => [0, 1, 2, 3],
        }
    }

    /// The destination the waking eye looks at, at `s` seconds of it.
    fn glance(&self, s: f64) -> Option<usize> {
        let i = ((s - FIRST) / NEXT).floor();
        let order = self.order();
        (i >= 0.0).then(|| order.get(i as usize).copied()).flatten()
    }

    /// How each destination is at `s` seconds of the waking.
    fn lids(&self, s: f64) -> [Lid; 4] {
        let mut lids = [Lid::OPEN; 4];
        for (n, i) in self.order().into_iter().enumerate() {
            let s = s - FIRST - NEXT * n as f64;
            lids[i] = Lid {
                open: (s / OPENING).clamp(0.0, 1.0),
                red: 1.0 - ((s - OPENING) / COOLING).clamp(0.0, 1.0),
            };
        }
        lids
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
            let fps = if self.waking_up() {
                WAKING_FPS
            } else {
                f64::from(Gaze::MAX_FPS)
            };
            let next = self.last_step + 1.0 / fps;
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
            cast: match self.wake {
                Wake::Awake => Cast::default(),
                Wake::Asleep => cast(0.0),
                Wake::Since(from) => cast(self.last_step - from),
            },
        };
        let s = match self.wake {
            Wake::Asleep => Some(0.0),
            Wake::Since(from) => Some(self.last_step - from),
            Wake::Awake => None,
        };
        self.layout.borrow_mut().kind = layout.kind;
        let at = At {
            sel: self.sel,
            lids: s.map_or([Lid::OPEN; 4], |s| self.lids(s)),
        };
        match layout.kind {
            Some(Kind::Big) => p.big(w, h, &at, &figures, look, &mut layout),
            Some(Kind::List) => p.list(w, h, &at, &figures, look, &mut layout),
            _ => {}
        }
        if let Some(s) = s {
            p.geass(w, h, (s - GEASS.0) / (GEASS.1 - GEASS.0), &layout);
        }
        layout.figures = figures.into();
        *self.layout.borrow_mut() = layout;
    }
}

/// How far `s` is from `from` to `to`, 0–1.
fn part(s: f64, (from, to): (f64, f64)) -> f64 {
    ((s - from) / (to - from)).clamp(0.0, 1.0)
}

fn smooth(k: f64) -> f64 {
    k * k * (3.0 - 2.0 * k)
}

/// What is in the iris at `s` seconds of the waking.
fn cast(s: f64) -> Cast {
    let none = Cast {
        lit: false,
        ..Cast::default()
    };
    if s >= GEASS.0 {
        // empty while it flies; then it lights again, with a ring that opens
        let k = part(s, (GEASS.1 - 0.12, GEASS.1 + 0.14));
        return Cast {
            lit: k > 0.0,
            ring: (k > 0.0 && k < 1.0).then_some(k),
            ..none
        };
    }
    let u = part(s, (LIGHTS, GEASS.0));
    let within = |span: (f64, f64)| (u > span.0 && u < span.1).then(|| part(u, span));
    // two rings close on the pupil, and one opens when it is done
    let closing = within((0.0, 0.22)).or(within((0.26, 0.46)));
    let opening = within((0.78, 1.0));
    // a slit grows, then swells, and is the wings
    let tall = 0.92 * smooth(part(u, (0.18, 0.40)));
    let slit = if u < 0.54 {
        (tall, 0.05 + 0.10 * part(u, (0.42, 0.54)))
    } else {
        (0.0, 0.0)
    };
    // out and down, up over the pupil, and to their place
    let wings = (u >= 0.54).then(|| {
        let up = 2.0 * smooth(part(u, (0.56, 0.78))) - 1.0;
        up - smooth(part(u, (0.80, 0.98)))
    });
    let flash = within((0.70, 0.86)).map_or(0.0, |k| 0.30 * (1.0 - (2.0 * k - 1.0).abs()));
    Cast {
        ring: closing.map(|k| 1.0 - k).or(opening),
        slit,
        wings,
        flash,
        ..none
    }
}

/// A destination's figure: its text and role, and what it measures.
#[derive(Clone, Debug, PartialEq)]
struct Figure {
    value: String,
    role: Role,
    what: &'static str,
    /// Its meter, 0–1, in the steps that can be seen: a change nobody would
    /// see must not draw.
    level: Option<f64>,
}

fn figures(facts: &Facts) -> [Figure; 4] {
    let figure = |tab: Tab, what, value: Option<(String, Role)>, level: Option<f64>| {
        let (value, role) = value.unwrap_or(("—".into(), Role::Dim));
        Figure {
            value,
            // a screen that does not exist yet stays dimmed, figure and all
            role: if tab.available() { role } else { Role::Off },
            what,
            level: level.map(|v| (v.clamp(0.0, 1.0) * 12.0).round() / 12.0),
        }
    };
    let watts = |n: Now| {
        let text = crate::modules::energy::panel::watts(Some(n.watts));
        (text, n.band.role())
    };
    let band = |n: Now| (n.band as usize + 1) as f64 / 5.0;
    let hundred = |p: f64| p / 100.0;
    let load = |l: f64| (format!("{l:.0} %"), Role::Ok);
    let used = |p: f64| (format!("{p:.0} %"), disk::full(p));
    let temp = |t: f64| (format!("{t:.0} °C"), sensors::heat(t, false));
    [
        figure(
            Tab::Energy,
            "ahora",
            facts.now.map(watts),
            facts.now.map(band),
        ),
        figure(
            Tab::System,
            "CPU",
            facts.cpu.map(load),
            facts.cpu.map(hundred),
        ),
        figure(
            Tab::Sensors,
            "temp. GPU",
            facts.gpu.map(temp),
            facts.gpu.map(|t| (t - 20.0) / 80.0),
        ),
        figure(
            Tab::Disk,
            "usado",
            facts.disk.map(used),
            facts.disk.map(hundred),
        ),
    ]
}

/// How a destination is: it opens as an eye does, red until it cools.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lid {
    open: f64,
    red: f64,
}

impl Lid {
    const OPEN: Lid = Lid {
        open: 1.0,
        red: 0.0,
    };

    /// `c`, as red as it is.
    fn tint(self, c: Color) -> Color {
        mix(c, palette::GEASS, self.red)
    }

    /// How much of `w` columns and `h` rows show: first a line, from its
    /// middle out, and then its two lids part.
    fn part(self, w: i32, h: i32) -> (i32, i32) {
        const LINE: f64 = 0.4;
        let ease = |k: f64| 1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(2);
        let across = f64::from(w) * ease(self.open / LINE);
        let down = f64::from(h) * ease((self.open - LINE) / (1.0 - LINE));
        // as many cells at one side as at the other
        let even = |n: f64, all: i32| all - 2 * ((f64::from(all) - n) / 2.0).round() as i32;
        (even(across, w), even(down, h))
    }
}

/// The selected destination, and how each one is.
struct At {
    sel: usize,
    lids: [Lid; 4],
}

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
    fn big(&mut self, w: i32, h: i32, at: &At, f: &[Figure; 4], look: Look, l: &mut Layout) {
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
    fn dest(&mut self, x: i32, y: i32, w: i32, h: i32, i: usize, at: &At, f: &Figure) {
        let (tab, lid) = (DESTS[i], at.lids[i]);
        let (pw, ph) = lid.part(w, h);
        if pw <= 0 {
            return;
        }
        let red = Style::default().fg(palette::GEASS);
        if ph < 2 {
            // the lids, still together
            self.c
                .hline(x + (w - pw) / 2, x + (w + pw) / 2 - 1, y + h / 2, '━', red);
            return;
        }
        let top = y + (h - ph) / 2;
        let ground = self.roles.layer(0);
        let (rim, inner) = if i == at.sel {
            self.roles.chosen_box()
        } else {
            (self.roles.layer(1), self.roles.layer(1))
        };
        let place = (x, top, w, ph);
        if i == at.sel || lid.red > 0.0 {
            let rim = mix(rim, palette::GEASS, 0.8 * lid.red);
            panel::rimmed(&mut self.c, place, (rim, inner), ground);
        } else {
            panel::draw(&mut self.c, place, inner, ground);
        }

        let on = tab.available();
        let role = |r: Role| if on { r } else { Role::Off };
        let what = match (on, f.value.as_str()) {
            (true, _) => f.what.to_string(),
            (_, "—") => "pronto".into(),
            _ => format!("{} · pronto", f.what),
        };
        let name = format!("{} {}", tab.key(), tab.name());
        let lines = [
            (1, name, role(Role::Fg), true),
            (3, f.value.clone(), f.role, true),
            (4, what, role(Role::Dim), false),
        ];
        for (row, text, role, bold) in lines {
            if (top + 1..top + ph - 1).contains(&(y + row)) {
                let mut st = Style::default().fg(lid.tint(self.roles.get(role)));
                if bold {
                    st = st.add_modifier(Modifier::BOLD);
                }
                self.text(x + 2, y + row, &text, st);
            }
        }
        if ph == h && f.level.is_some() {
            let tinted = |r| Style::default().fg(lid.tint(self.roles.get(r)));
            let ink = meter::Ink {
                lit: tinted(role(f.role)),
                off: tinted(Role::Off),
                mark: tinted(Role::Fg),
            };
            let level = Level {
                now: f.level,
                peak: None,
            };
            let place = (x + w - 2 - meter::W, y + h - 2);
            meter::draw(&mut self.c, place, h - 2, level, ink);
        }
    }

    /// The Geass on its way, from 0, in the eye, to 1, when it has passed.
    fn geass(&mut self, w: i32, h: i32, k: f64, l: &Layout) {
        let Some((from, half)) = l.sigil.filter(|_| k > 0.0 && k < 1.0) else {
            return;
        };
        let (dw, dh) = (f64::from(w) * 2.0, f64::from(h) * 4.0);
        // it comes at an even speed: what is near grows faster
        let last = eye::passed(dw.hypot(dh) / 2.0);
        let size = half * (last / half).powf(k * k * (1.6 - 0.6 * k));
        // from the eye to the middle of the screen
        let (x, y) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let near = (size / dw).min(1.0);
        let at = (from.0 + (x - from.0) * near, from.1 + (y - from.1) * near);
        // darker the more it covers: it must not dazzle
        let color = mix(palette::GEASS, palette::GEASS_DEEP, 0.75 * near * near);
        // they fold, beat down as it comes, and open as it passes
        let fold = smooth(part(k, (0.0, 0.22)));
        let beat = 2.0 * smooth(part(k, (0.22, 0.60)));
        let wings = fold - beat + smooth(part(k, (0.60, 0.95)));
        let sparks = (k * 12.0) as u32;
        eye::geass(&mut self.c, at, size, wings, color, sparks);
    }

    /// The destinations one per row, under a small eye if it fits.
    fn list(&mut self, w: i32, h: i32, at: &At, f: &[Figure; 4], look: Look, l: &mut Layout) {
        let y0 = h - 2 - 4;
        for (i, fig) in f.iter().enumerate() {
            let tab = DESTS[i];
            let y = y0 + i as i32;
            let row_w = w - 4;
            l.dests.push((self.rect(2, y, row_w, 1), i));
            let (on, lid) = (tab.available(), at.lids[i]);
            let shown = lid.part(row_w, 1).0;
            let first = 2 + (row_w - shown) / 2;
            let mark = if i == at.sel { "►" } else { " " };
            let text = format!("{mark} {} {}", tab.key(), tab.name());
            let soon = !on && fig.value == "—";
            let value = if soon { "pronto" } else { fig.value.as_str() };
            let role = match () {
                _ if i == at.sel => Role::Accent,
                _ if on => Role::Fg,
                _ => Role::Off,
            };
            let mut st = Style::default();
            if i == at.sel {
                let ground = mix(self.roles.chosen(), palette::GEASS, 0.3 * lid.red);
                st = st.bg(ground).add_modifier(Modifier::BOLD);
            }
            self.c.fill(first, y, shown, 1, ' ', st);
            let vx = 2 + row_w - 1 - value.chars().count() as i32;
            for (x, text, role) in [(2, text.as_str(), role), (vx, value, fig.role)] {
                let st = st.fg(lid.tint(self.roles.get(role)));
                for (x, ch) in (x..).zip(text.chars()) {
                    if (first..first + shown).contains(&x) {
                        self.c.set(x, y, ch, st);
                    }
                }
            }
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
        l.sigil = eye::sigil(ew, h).map(|((sx, sy), half)| {
            let at = (f64::from(ex) + sx, f64::from(y) + sy);
            (at, half)
        });
    }
}
