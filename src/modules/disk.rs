//! Disk: what fills it. The free space on top, and under it the last scan in
//! three views: by folders, by kinds of file, and what grew.
//!
//! The scans come from the disk's thread (`disk::run`). `s` starts one, in a
//! process of its own, or cancels it. Nothing here moves by itself.

use super::sensors::{DASH, gib};
use super::system::size;
use crate::app::{Action, FrameCtx};
use crate::data::space;
use crate::disk::growth::{Branch, Growth, Period};
use crate::disk::kinds::Kind;
use crate::disk::run::{Ask, End, Found, Report, Unsaved, Walking};
use crate::disk::{Scan, What};
use crate::hw::{Hardware, Space};
use crate::modules::energy::live;
use crate::theme::{Role, Roles};
use crate::ui::es;
use crate::ui::kit::{Canvas, Line, fit};
use chrono::{TimeZone, Utc};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// Smallest area drawn (the tab bar takes one more row).
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 20;
/// The list grows no wider: the eye would lose the row on its way to the
/// numbers.
const LIST_W: i32 = 120;
/// Seconds between two looks at `space.tsv` while the screen is up; it has a
/// new row as often.
const EVERY: f64 = 600.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Folders,
    Kinds,
    Growth,
}

impl View {
    /// In the order of the arrows.
    const ALL: [View; 3] = [View::Folders, View::Kinds, View::Growth];

    fn name(self) -> &'static str {
        match self {
            View::Folders => "Carpetas",
            View::Kinds => "Tipos",
            View::Growth => "Qué creció",
        }
    }
}

fn period_name(p: Period) -> &'static str {
    match p {
        Period::Day => "día",
        Period::Week => "semana",
        Period::Month => "mes",
    }
}

/// What a click can land on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    View(View),
    Period(Period),
    /// The folder this many names from `/`.
    Level(usize),
    Row(usize),
    /// "s escanear" in the bottom line.
    Scan,
}

/// Where the last frame put things, for the mouse and the page keys.
#[derive(Debug, Default)]
struct Layout {
    hits: Vec<(Rect, Hit)>,
    /// Rows that fit.
    page: usize,
}

/// A line of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row<'a> {
    /// A node of the scan.
    Node(usize),
    /// What is too small to have a line, in the open folder.
    Rest(u64),
    Kind(Kind, u64),
    Grew(&'a Branch),
}

#[derive(Debug, Default)]
pub struct Disk {
    pub view: View,
    pub period: Period,
    /// The open folder's names, from `/`.
    path: Vec<String>,
    /// The selected line of each view.
    at: [usize; 3],
    /// The first line on screen.
    top: Cell<usize>,
    /// `None` until the disk's thread has answered.
    found: Option<Option<Arc<Found>>>,
    /// The free space of the last two days.
    space: Vec<space::Row>,
    /// A scan is running.
    walking: Option<Walking>,
    /// How the last one ended, when that is worth telling.
    end: Option<End>,
    order: Option<Ask>,
    /// When the thread was last asked to load, on the app's clock.
    asked: Option<f64>,
    layout: RefCell<Layout>,
}

impl Disk {
    /// The last scan.
    fn scan(&self) -> Option<&Scan> {
        Some(&self.found.as_ref()?.as_ref()?.scan)
    }

    fn growth(&self) -> Option<&Growth> {
        let i = Period::ALL.iter().position(|&p| p == self.period)?;
        self.found.as_ref()?.as_ref()?.growth[i].as_ref()
    }

    /// It was just opened and has nothing to show yet.
    pub fn waiting(&self) -> bool {
        self.found.is_none()
    }

    pub fn scanning(&self) -> bool {
        self.walking.is_some()
    }

    /// What the disk's thread has to be told, once.
    pub fn order(&mut self) -> Option<Ask> {
        self.order.take()
    }

    /// Whether to load now, at `t` on the app's clock: just on screen, or
    /// there for long.
    pub fn due(&mut self, on_screen: bool, t: f64) -> bool {
        if !on_screen {
            self.asked = None;
            return false;
        }
        let due = self.asked.is_none_or(|at| t - at >= EVERY);
        if due {
            self.asked = Some(t);
        }
        due
    }

    /// Whether what it shows changed.
    pub fn apply(&mut self, report: Report) -> bool {
        match report {
            Report::Space(rows) => {
                let changed = rows != self.space;
                self.space = rows;
                return changed;
            }
            Report::Walking(w) => self.walking = Some(w),
            Report::Ended(end) => {
                self.walking = None;
                self.end = (end != End::Saved).then_some(end);
            }
            Report::Found(found) => {
                // the same folder and line, if they are still there
                let name = self.selected_name();
                if let Some(f) = &found {
                    let (_, n) = f.scan.follow(&self.path);
                    self.path.truncate(n);
                }
                self.found = Some(found);
                if let Some(name) = name {
                    self.select_name(&name);
                }
                let last = self.rows().len().saturating_sub(1);
                self.at[self.view as usize] = self.at[self.view as usize].min(last);
            }
        }
        true
    }

    /// The name of the selected folder or file.
    fn selected_name(&self) -> Option<String> {
        let (at, open) = self.folder()?;
        let i = self.at[View::Folders as usize];
        match folder_rows(open, at).get(i)? {
            Row::Node(j) => Some(open.nodes[*j].name.clone()),
            _ => None,
        }
    }

    fn select_name(&mut self, name: &str) {
        let Some((at, scan)) = self.folder() else {
            return;
        };
        let rows = folder_rows(scan, at);
        let same = |r: &Row| matches!(r, Row::Node(j) if scan.nodes[*j].name == name);
        self.at[View::Folders as usize] = rows.iter().position(same).unwrap_or(0);
    }

    /// The open folder's place in the scan.
    fn folder(&self) -> Option<(usize, &Scan)> {
        let scan = self.scan()?;
        Some((scan.follow(&self.path).0, scan))
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let Some((at, scan)) = self.folder() else {
            return Vec::new();
        };
        match self.view {
            View::Folders => folder_rows(scan, at),
            View::Kinds => {
                let mut all: Vec<(Kind, u64)> = Kind::ALL.into_iter().zip(scan.kinds).collect();
                all.sort_by_key(|k| std::cmp::Reverse(k.1));
                all.into_iter().map(|(k, b)| Row::Kind(k, b)).collect()
            }
            View::Growth => {
                let branches = self.growth().map(|g| g.branches.iter());
                branches.into_iter().flatten().map(Row::Grew).collect()
            }
        }
    }

    pub fn on_key(&mut self, code: KeyCode) -> Action {
        let told = matches!(self.end, Some(End::Cancelled | End::Busy | End::Failed));
        if told {
            self.end = None;
        }
        match self.act(code) {
            Action::None if told => Action::Redraw,
            action => action,
        }
    }

    fn act(&mut self, code: KeyCode) -> Action {
        let page = self.layout.borrow().page.max(1) as isize;
        match code {
            KeyCode::Up => self.step(-1),
            KeyCode::Down => self.step(1),
            KeyCode::PageUp => self.step(-page),
            KeyCode::PageDown => self.step(page),
            KeyCode::Home => self.step(isize::MIN),
            KeyCode::End => self.step(isize::MAX),
            KeyCode::Left => self.turn(-1),
            KeyCode::Right => self.turn(1),
            KeyCode::Enter => self.enter(),
            KeyCode::Char('s') => self.scan_or_cancel(),
            KeyCode::Char(c @ ('t' | 'w' | 'm')) if self.view == View::Growth => {
                self.set_period(match c {
                    't' => Period::Day,
                    'w' => Period::Week,
                    _ => Period::Month,
                })
            }
            KeyCode::Esc | KeyCode::Backspace => self.undo(),
            _ => Action::Ignored,
        }
    }

    fn scan_or_cancel(&mut self) -> Action {
        self.end = None;
        self.order = Some(if self.scanning() {
            Ask::Cancel
        } else {
            self.walking = Some(Walking::default());
            Ask::Scan
        });
        Action::Redraw
    }

    fn turn(&mut self, by: isize) -> Action {
        let at = self.view as usize;
        match at.checked_add_signed(by).and_then(|i| View::ALL.get(i)) {
            Some(&v) => {
                self.view = v;
                Action::Redraw
            }
            None => Action::None,
        }
    }

    fn set_period(&mut self, p: Period) -> Action {
        self.period = p;
        self.at[View::Growth as usize] = 0;
        Action::Redraw
    }

    fn step(&mut self, by: isize) -> Action {
        let Some(last) = self.rows().len().checked_sub(1) else {
            return Action::None;
        };
        let at = &mut self.at[self.view as usize];
        *at = at.saturating_add_signed(by).min(last);
        Action::Redraw
    }

    /// Into the selected folder; from what grew, to where it is.
    fn enter(&mut self) -> Action {
        let (Some(scan), Some(&row)) = (self.scan(), self.rows().get(self.at[self.view as usize]))
        else {
            return Action::None;
        };
        match row {
            Row::Node(i) if matches!(scan.nodes[i].what, What::Folder { .. }) => {
                let name = scan.nodes[i].name.clone();
                self.path.push(name);
                self.at[View::Folders as usize] = 0;
            }
            Row::Grew(b) => {
                let (mut path, file) = (b.path.clone(), b.file);
                let name = if file { path.pop() } else { None };
                self.path = path;
                self.view = View::Folders;
                self.at[View::Folders as usize] = 0;
                if let Some(name) = name {
                    self.select_name(&name);
                }
            }
            _ => return Action::None,
        }
        Action::Redraw
    }

    /// Esc leaves the open folder, on the line it was entered by. With
    /// nothing to leave it is not used, and the app goes Home.
    fn undo(&mut self) -> Action {
        if self.view != View::Folders || self.path.is_empty() {
            return Action::Ignored;
        }
        self.up_to(self.path.len() - 1);
        Action::Redraw
    }

    /// To the folder `level` names from `/`, on the line that leads to where
    /// it was.
    fn up_to(&mut self, level: usize) {
        if level < self.path.len() {
            let from = self.path.split_off(level);
            self.select_name(&from[0]);
        }
    }

    pub fn on_wheel(&mut self, down: bool) -> Action {
        self.step(if down { 1 } else { -1 })
    }

    /// A click on a line selects it, twice opens it. Returns whether anything
    /// was there.
    pub fn on_click(&mut self, col: u16, row: u16, double: bool) -> bool {
        let at = Position::new(col, row);
        let layout = self.layout.borrow();
        let hit = layout.hits.iter().find(|h| h.0.contains(at)).map(|h| h.1);
        drop(layout);
        match hit {
            Some(Hit::View(v)) => self.view = v,
            Some(Hit::Period(p)) => {
                self.set_period(p);
            }
            Some(Hit::Level(n)) => self.up_to(n),
            Some(Hit::Scan) => {
                self.scan_or_cancel();
            }
            Some(Hit::Row(_)) if double => {
                // what the first click chose
                self.enter();
            }
            Some(Hit::Row(i)) => self.at[self.view as usize] = i,
            None => return false,
        }
        true
    }

    /// How far the running scan is, in %. What it counts is not what the
    /// filesystem says is in use (compression, snapshots), so the last scan
    /// tells how one compares with the other.
    fn progress(&self) -> Option<f64> {
        let w = self.walking.filter(|w| w.used > 0)?;
        let ratio = self.scan().filter(|s| s.used > 0 && s.total() > 0);
        let ratio = ratio.map_or(1.0, |s| s.total() as f64 / s.used as f64);
        Some((100.0 * w.bytes as f64 / (w.used as f64 * ratio)).min(99.0))
    }

    /// How much more is used than a day ago.
    fn since_yesterday(&self, space: Option<Space>, now: i64) -> Option<i64> {
        let s = space?;
        space::since_yesterday(&self.space, s.total.saturating_sub(s.free), now)
    }

    /// The always-on-top window. 30 columns.
    pub fn render_mini(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx, hw: &Hardware) {
        let now = ctx.now.timestamp();
        let space = hw.fresh(now).and_then(|s| s.space);
        let roles = ctx.theme.roles();
        let mut c = Canvas::new(f.buffer_mut(), area);
        let st = |r: Role| Style::default().fg(roles.get(r));
        let used = space.and_then(used_percent);
        let scan = match (self.walking, self.scan()) {
            (Some(_), _) => (percent_text(self.progress()), Role::Info),
            (_, Some(s)) => (when(s.at, ctx), Role::Fg),
            _ => (DASH.into(), Role::Dim),
        };
        let lines = [
            (
                "Disco usado",
                used.map_or(DASH.into(), |p| format!("{p:.0} %")),
                used.map_or(Role::Dim, full),
            ),
            (
                "Libre",
                space.map_or(DASH.into(), |s| size(s.available)),
                Role::Fg,
            ),
            {
                let d = self.since_yesterday(space, now);
                ("Desde ayer", d.map_or(DASH.into(), signed), Role::Fg)
            },
            (
                if self.scanning() {
                    "Escaneando"
                } else {
                    "Escaneo"
                },
                scan.0,
                scan.1,
            ),
        ];
        for (y, (label, value, role)) in (0..).zip(lines) {
            c.text(0, y, label, st(Role::Dim));
            let role = if value == DASH { Role::Dim } else { role };
            let x = 30 - value.chars().count() as i32;
            c.text(x, y, &value, st(role).add_modifier(Modifier::BOLD));
        }
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx, hw: &Hardware) {
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        let mut p = Painter {
            c: Canvas::new(f.buffer_mut(), area),
            roles: ctx.theme.roles(),
            area,
            ctx,
            layout: Layout::default(),
        };
        p.frame(w, h, &live::clock(ctx));
        let lw = (w - 4).min(LIST_W);
        let now = ctx.now.timestamp();
        p.space(self, hw.fresh(now).and_then(|s| s.space), lw);
        p.state(self, 3, lw);
        p.views(self, 5, lw);
        // two lines of notes under the list, where there is room for them
        let notes = if h >= 24 { 2 } else { 1 };
        p.list(self, 6, lw, h - 8 - notes);
        p.notes(self, h - 1 - notes, notes, lw);
        p.keys(self, w, h);
        *self.layout.borrow_mut() = p.layout;
    }
}

/// What is in the folder `at`, the largest first, and last what has no line
/// of its own.
fn folder_rows(scan: &Scan, at: usize) -> Vec<Row<'static>> {
    let mut nodes: Vec<usize> = scan.children(at).collect();
    nodes.sort_by_key(|&i| (std::cmp::Reverse(scan.nodes[i].bytes), i));
    let listed: u64 = nodes.iter().map(|&i| scan.nodes[i].bytes).sum();
    let all = scan.nodes.get(at).map_or(0, |n| n.bytes);
    let rest = all.saturating_sub(listed);
    let rest = (rest > 0).then_some(Row::Rest(rest));
    nodes.into_iter().map(Row::Node).chain(rest).collect()
}

/// As `df` tells it: of what the user can get, without root's reserve.
pub fn used_percent(s: Space) -> Option<f64> {
    let used = s.total.checked_sub(s.free)?;
    let all = used + s.available;
    (all > 0).then(|| 100.0 * used as f64 / all as f64)
}

/// The role of a disk this full, in %.
pub fn full(percent: f64) -> Role {
    match percent {
        p if p >= 95.0 => Role::Critical,
        p if p >= 85.0 => Role::Warn,
        _ => Role::Ok,
    }
}

fn percent_text(p: Option<f64>) -> String {
    p.map_or("empezando".into(), |p| format!("~{p:.0} %"))
}

/// `+14.0 GiB`, `−320 MiB`.
fn signed(bytes: i64) -> String {
    let text = size(bytes.unsigned_abs());
    match bytes {
        _ if text == "0 MiB" => text,
        b if b < 0 => format!("−{text}"),
        _ => format!("+{text}"),
    }
}

/// `hoy 23:55`, `ayer 9:10`, `dom 13 dic`.
fn when(at: i64, ctx: &FrameCtx) -> String {
    let Some(t) = Utc.timestamp_opt(at, 0).single() else {
        return DASH.into();
    };
    let t = t.with_timezone(&ctx.tz);
    let (day, today) = (t.date_naive(), ctx.now.with_timezone(&ctx.tz).date_naive());
    match (today - day).num_days() {
        0 | 1 => format!("{} {}", es::ago(day, today), t.format("%-H:%M")),
        _ => es::date_short(day),
    }
}

/// `1 863 287`
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The end of a path in `n` cells: that is where it says which one it is.
fn tail(text: &str, n: usize) -> String {
    let long = text.chars().count();
    if long <= n {
        return text.into();
    }
    let kept: String = text.chars().skip(long + 1 - n.max(1)).collect();
    format!("…{kept}")
}

struct Painter<'a> {
    c: Canvas<'a>,
    roles: Roles,
    area: Rect,
    ctx: &'a FrameCtx<'a>,
    layout: Layout,
}

impl Painter<'_> {
    fn st(&self, r: Role) -> Style {
        Style::default().fg(self.roles.get(r))
    }

    /// Returns the column after it.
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

    /// Text that ends before the column `end`; returns where it starts.
    fn right(&mut self, end: i32, y: i32, s: &str, r: Role) -> i32 {
        let x = end - s.chars().count() as i32;
        self.text(x, y, s, r);
        x
    }

    fn hit(&mut self, x: i32, y: i32, w: i32, hit: Hit) {
        let rect = Rect::new(
            self.area.x + x as u16,
            self.area.y + y as u16,
            w.max(0) as u16,
            1,
        );
        self.layout.hits.push((rect, hit));
    }

    fn frame(&mut self, w: i32, h: i32, clock: &str) {
        let border = self.st(Role::Border);
        self.c.boxed(0, 0, w, h, Line::Round, border);
        self.text_b(2, 0, " aegis ", Role::Accent);
        self.right(w - 2, 0, &format!(" {clock} "), Role::Dim);
    }

    /// `n` of `w` cells lit, in halftone dots.
    fn bar(&mut self, x: i32, y: i32, w: i32, share: f64, role: Role) {
        let on = (share * f64::from(w)).round() as i32;
        // anything at all is a dot
        let on = on.clamp(i32::from(share > 0.0), w);
        let (lit, dim) = (self.st(role), self.st(Role::Off));
        self.c.hline(x, x + on - 1, y, '●', lit);
        if on < w {
            self.c.hline(x + on, x + w - 1, y, '·', dim);
        }
    }

    /// How full the disk is now, and since yesterday.
    fn space(&mut self, d: &Disk, space: Option<Space>, w: i32) {
        let Some(s) = space else {
            self.text(2, 1, "espacio: —", Role::Dim);
            return;
        };
        let percent = used_percent(s).unwrap_or(0.0);
        let role = full(percent);
        let x = self.text_b(2, 1, &format!("{percent:.0} % usado"), role);
        let used = s.total.saturating_sub(s.free);
        let of = format!(" · {} de {} GiB", gib(used), gib(s.total));
        let free = format!("{} libres", size(s.available));
        let end = self.right(2 + w, 1, &free, Role::Fg);
        let day = d.since_yesterday(space, self.ctx.now.timestamp());
        let day = match day.map(signed) {
            None => format!(" · {DASH} desde ayer"),
            Some(d) if d == "0 MiB" => " · igual que ayer".into(),
            Some(d) => format!(" · {d} desde ayer"),
        };
        // where both do not fit, what changed says more
        let n = |s: &str| s.chars().count() as i32;
        let x = if x + n(&of) + n(&day) < end {
            self.text(x, 1, &of, Role::Dim)
        } else {
            x
        };
        self.text(x, 1, &day, Role::Fg);
        self.bar(2, 2, w, percent / 100.0, role);
    }

    /// The scan on screen, or the one that is running.
    fn state(&mut self, d: &Disk, y: i32, w: i32) {
        if let Some(walking) = d.walking {
            let x = self.text_b(2, y, "Escaneando", Role::Info);
            let text = match d.progress() {
                Some(p) => format!(
                    " ~{p:.0} % · {} archivos · {}",
                    thousands(walking.files),
                    size(walking.bytes)
                ),
                None => "…".into(),
            };
            self.text(x, y, &text, Role::Fg);
            return;
        }
        let bad = match &d.end {
            Some(End::Cancelled) => Some("escaneo cancelado".to_string()),
            Some(End::Busy) => Some("otro aegis ya está escaneando".into()),
            Some(End::Failed) => Some("el escaneo no terminó: s para repetirlo".into()),
            Some(End::Unsaved(why)) => Some(match why {
                Unsaved::Full => "no se guardó: el disco está lleno".into(),
                Unsaved::Denied => "no se guardó: sin permiso para escribir".into(),
                Unsaved::Other(e) => format!("no se guardó: {e}"),
            }),
            Some(End::Saved) | None => None,
        };
        let (text, role) = match (&d.found, d.scan()) {
            (None, _) => ("leyendo el último escaneo…".into(), Role::Dim),
            (_, None) => (
                "todavía no hay escaneos: s para el primero".into(),
                Role::Fg,
            ),
            (_, Some(s)) => {
                let shut = match s.denied {
                    0 => String::new(),
                    1 => " · 1 carpeta sin acceso".into(),
                    n => format!(" · {n} carpetas sin acceso"),
                };
                let when = when(s.at, self.ctx);
                let long = format!("escaneo: {when} · {} archivos{shut}", thousands(s.files));
                let short = format!("escaneo: {when}{shut}");
                let fits = long.chars().count() as i32 <= w;
                (if fits { long } else { short }, Role::Dim)
            }
        };
        match bad {
            Some(bad) => self.text(2, y, &fit(&bad, w as usize), Role::Warn),
            None => self.text(2, y, &fit(&text, w as usize), role),
        };
    }

    /// The three views, and what the one on screen is about: its folder, or
    /// how far back it looks.
    fn views(&mut self, d: &Disk, y: i32, w: i32) {
        let mut x = 2;
        for v in View::ALL {
            let label = format!(" {} ", v.name());
            let n = label.chars().count() as i32;
            let st = if v == d.view {
                self.st(Role::Accent)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                self.st(Role::Dim)
            };
            self.c.text(x, y, &label, st);
            self.hit(x, y, n, Hit::View(v));
            x += n + 1;
        }
        let end = 2 + w;
        match d.view {
            View::Folders if d.scan().is_some() => self.path(d, x + 1, y, end),
            View::Growth => {
                let labels = Period::ALL.map(|p| format!(" {} ", period_name(p)));
                let all: usize = labels.iter().map(|l| l.chars().count()).sum();
                let mut x = end - all as i32;
                for (p, label) in Period::ALL.into_iter().zip(labels) {
                    let st = if p == d.period {
                        self.st(Role::Highlight).add_modifier(Modifier::BOLD)
                    } else {
                        self.st(Role::Dim)
                    };
                    self.c.text(x, y, &label, st);
                    let n = label.chars().count() as i32;
                    self.hit(x, y, n, Hit::Period(p));
                    x += n;
                }
            }
            _ => {}
        }
    }

    /// The open folder, each of its names a way back to it. The first ones go
    /// when they do not all fit.
    fn path(&mut self, d: &Disk, x: i32, y: i32, end: i32) {
        let names: Vec<&str> = std::iter::once("/")
            .chain(d.path.iter().map(String::as_str))
            .collect();
        let room = (end - x).max(0) as usize;
        let last = names.len() - 1;
        let mut first = last;
        let mut used = names[last].chars().count();
        while first > 0 {
            let more = names[first - 1].chars().count() + 3;
            let mark = if first > 1 { 2 } else { 0 };
            if used + more + mark > room {
                break;
            }
            used += more;
            first -= 1;
        }
        let cut = first > 0 && used + 2 <= room;
        let mut x = end - (used.min(room) + if cut { 2 } else { 0 }) as i32;
        if cut {
            let from = x;
            x = self.text(x, y, "… ", Role::Dim);
            self.hit(from, y, 1, Hit::Level(first - 1));
        }
        for (i, name) in names.iter().enumerate().skip(first) {
            let from = x;
            x = if i == last {
                self.text_b(x, y, &fit(name, room), Role::Fg)
            } else {
                self.text(x, y, name, Role::Info)
            };
            self.hit(from, y, x - from, Hit::Level(i));
            if i < last {
                x = self.text(x, y, " › ", Role::Dim);
            }
        }
    }

    /// The columns' titles at `y`, and under them the lines that fit in
    /// `room`, the selected one always among them.
    fn list(&mut self, d: &Disk, y: i32, w: i32, room: i32) {
        let Some(scan) = d.scan() else {
            return;
        };
        let rows = d.rows();
        let end = 2 + w;
        // from the right: files, share, its bar, size
        let grown = d.view == View::Growth;
        let bar = if w >= 88 { 20 } else { 0 };
        let files = if d.view == View::Folders && w >= 72 {
            12
        } else {
            0
        };
        let share = if grown { 0 } else { 8 };
        let bar = if grown { 0 } else { bar };
        let (size_w, grew_w) = (12, if grown { 12 } else { 0 });
        let title = match d.view {
            View::Folders => "Nombre",
            View::Kinds => "Tipo",
            View::Growth => "Carpeta",
        };
        if grown && rows.is_empty() {
            let text = match d.growth() {
                None => "hace falta otro escaneo, de otro día, para comparar",
                Some(_) => "nada creció 1 MiB o más",
            };
            self.text(3, y + 1, text, Role::Dim);
        } else {
            self.text(3, y, title, Role::Dim);
            self.right(end - 1 - files - share - bar, y, "Tamaño", Role::Fg);
            if share > 0 {
                self.right(end - 1 - files, y, "%", Role::Dim);
            }
            if files > 0 {
                self.right(end - 1, y, "Archivos", Role::Dim);
            }
            if grown {
                self.right(end - 1 - size_w, y, "Creció", Role::Fg);
            }
        }

        let page = room.max(0) as usize;
        self.layout.page = page;
        let at = d.at[d.view as usize].min(rows.len().saturating_sub(1));
        let top = d.top.get().min(rows.len().saturating_sub(page));
        let top = top.min(at).max((at + 1).saturating_sub(page));
        d.top.set(top);
        let whole = match d.view {
            View::Folders => d.folder().map_or(0, |(i, s)| s.nodes[i].bytes),
            _ => scan.total(),
        };
        let name_w = (w - 2 - files - share - bar - size_w - grew_w).max(0) as usize;
        for (line, (i, row)) in (0..).zip(rows.iter().enumerate().skip(top).take(page)) {
            let ry = y + 1 + line;
            let on = i == at;
            let (mut name, bytes, count, mut role) = match *row {
                Row::Node(j) => {
                    let n = &scan.nodes[j];
                    match n.what {
                        What::Folder { files } => (
                            format!("{}/", n.name),
                            n.bytes,
                            Some(thousands(files)),
                            Role::Fg,
                        ),
                        What::File => (n.name.clone(), n.bytes, None, Role::Info),
                        What::Denied => (format!("{}/", n.name), n.bytes, None, Role::Dim),
                    }
                }
                Row::Rest(b) => ("lo demás".into(), b, None, Role::Dim),
                Row::Kind(k, b) => (k.name().into(), b, None, Role::Fg),
                Row::Grew(b) => {
                    let new = if b.new { " · nueva" } else { "" };
                    let slash = if b.file { "" } else { "/" };
                    let room = name_w.saturating_sub(new.chars().count());
                    let path = format!("/{}{slash}", b.path.join("/"));
                    (
                        format!("{}{new}", tail(&path, room)),
                        b.bytes,
                        None,
                        Role::Fg,
                    )
                }
            };
            if d.view != View::Growth {
                name = fit(&name, name_w);
            }
            if on {
                // the window draws no background: a mark, and its own colour
                self.text_b(2, ry, "›", Role::Accent);
                role = Role::Accent;
            }
            if on {
                self.text_b(3, ry, &name, role);
            } else {
                self.text(3, ry, &name, role);
            }
            let shut = matches!(*row, Row::Node(j) if scan.nodes[j].what == What::Denied);
            let edge = end - 1 - files - share - bar;
            if shut {
                self.right(edge, ry, "sin acceso", Role::Dim);
                self.hit(2, ry, w, Hit::Row(i));
                continue;
            }
            let quiet = matches!(row, Row::Rest(_)) || grown;
            let role = match (on, quiet) {
                (true, _) => Role::Accent,
                (_, true) => Role::Dim,
                _ => Role::Highlight,
            };
            self.right(edge, ry, &size(bytes), role);
            if let Row::Grew(b) = row {
                let role = if on { Role::Accent } else { Role::Warn };
                self.right(end - 1 - size_w, ry, &signed(b.grew as i64), role);
            }
            if share > 0 {
                let part = bytes as f64 / whole.max(1) as f64;
                if bar > 0 {
                    let x = end - files - share - bar + 1;
                    let role = if quiet { Role::Dim } else { Role::Highlight };
                    self.bar(x, ry, bar - 1, part, role);
                }
                let text = format!("{:.1}", 100.0 * part);
                self.right(end - 1 - files, ry, &text, Role::Dim);
            }
            if let Some(count) = count.filter(|_| files > 0) {
                self.right(end - 1, ry, &count, Role::Dim);
            }
            self.hit(2, ry, w, Hit::Row(i));
        }
    }

    /// Under the list: what the sizes are, against what is really in use, or
    /// since when it grew; and what the scans take.
    fn notes(&mut self, d: &Disk, y: i32, lines: i32, w: i32) {
        let Some(Some(found)) = &d.found else {
            return;
        };
        let s = &found.scan;
        let more = s.total() >= s.used; // than what is in use
        let apart = size(s.total().abs_diff(s.used));
        let (total, used) = (size(s.total()), size(s.used));
        let options = match (d.view, d.growth()) {
            (View::Growth, Some(g)) => vec![format!(
                "desde el escaneo de {} · en total {}",
                when(g.since, self.ctx),
                signed(g.net)
            )],
            (View::Growth, None) => return,
            _ => {
                let (counted, why, sign) = if more {
                    ("sin comprimir", "lo que ahorra la compresión", "−")
                } else {
                    ("contado", "instantáneas, sin acceso y del sistema", "+")
                };
                vec![
                    format!("{counted}: {total} · en uso de verdad: {used} · {why}: {apart}"),
                    format!("{counted} {total} · en uso {used} · diferencia {apart}"),
                    format!("{counted} {total} · en uso {used} · {sign}{apart}"),
                ]
            }
        };
        let fits = |t: &&String| t.chars().count() as i32 <= w;
        let text = options.iter().find(fits).or(options.last()).cloned();
        self.text(2, y, &fit(&text.unwrap_or_default(), w as usize), Role::Dim);
        if lines > 1 {
            let (n, bytes) = found.kept;
            let mib = bytes as f64 / f64::from(1 << 20);
            let what = if n == 1 {
                "escaneo guardado"
            } else {
                "escaneos guardados"
            };
            let text = format!("{n} {what} · {mib:.1} MiB");
            self.text(2, y + 1, &text, Role::Dim);
        }
    }

    /// The bottom edge: the keys, with what Esc would do now, and which lines
    /// show when they do not all fit.
    fn keys(&mut self, d: &Disk, w: i32, h: i32) {
        let scan = if d.scanning() {
            "s cancelar"
        } else {
            "s escanear"
        };
        let esc = if d.view == View::Folders && !d.path.is_empty() {
            "esc subir"
        } else {
            "esc inicio"
        };
        let own = match d.view {
            View::Folders => "⏎ entrar · ",
            View::Kinds => "",
            View::Growth => "t w m periodo · ⏎ ir · ",
        };
        let options = [
            format!(" ←→ vista · ↑↓ elegir · {own}{scan} · r leer · {esc} · q salir "),
            format!(" ←→ vista · {own}{scan} · {esc} · q salir "),
            format!(" ←→ vista · {own}{scan} · {esc} "),
            format!(" {own}{scan} · {esc} "),
            format!(" {scan} · {esc} "),
        ];
        let (len, page, top) = (d.rows().len(), self.layout.page, d.top.get());
        let shown = if len > page && page > 0 {
            format!(" {}–{} de {len} ", top + 1, (top + page).min(len))
        } else {
            String::new()
        };
        self.right(w - 2, h - 1, &shown, Role::Dim);
        let room = w - 4 - shown.chars().count() as i32;
        let fits = |t: &&String| t.chars().count() as i32 <= room;
        if let Some(text) = options.iter().find(fits) {
            self.text(2, h - 1, text, Role::Dim);
            if let Some(at) = text.find(scan) {
                let x = 2 + text[..at].chars().count() as i32;
                self.hit(x, h - 1, scan.chars().count() as i32, Hit::Scan);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_short() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(1_863_287), "1 863 287");
        assert_eq!(thousands(120_000), "120 000");
        assert_eq!(signed(14 << 30), "+14.0 GiB");
        assert_eq!(signed(-(320 << 20)), "−320 MiB");
        assert_eq!(signed(-4096), "0 MiB");
        assert_eq!(tail("/home/ana/Steam/", 8), "…/Steam/");
        assert_eq!(tail("/usr/", 8), "/usr/");
    }

    #[test]
    fn full_as_df_says() {
        let space = Space {
            total: 100,
            free: 10,
            available: 5,
        };
        let p = used_percent(space).unwrap();
        assert!((p - 94.7).abs() < 0.1, "{p}");
        assert_eq!(used_percent(Space::default()), None);
        assert_eq!((full(50.0), full(90.0)), (Role::Ok, Role::Warn));
        assert_eq!(full(97.0), Role::Critical);
    }
}
