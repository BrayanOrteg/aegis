//! Disk: what fills it. The free space on top, and under it the last scan in
//! three views: by folders, by kinds of file, and what grew.
//!
//! The scans come from the disk's thread (`disk::run`). `s` starts one, in a
//! process of its own, or cancels it.
//!
//! Where there is room the list has a map beside it (`ui::treemap`): a box
//! for each line, as large as its share, with what is inside. Going into a
//! folder its map grows out of its box, once and fast. While a scan runs, a
//! floppy takes the map's place and says how far it is.
//!
//! Each of these is a section with its own ground (`ui::panel`), and so are
//! the map's boxes: what is chosen is the only one with the accent's.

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
use crate::theme::color::mix;
use crate::theme::{Role, Roles};
use crate::ui::es;
use crate::ui::kit::{Canvas, Line, fit};
use crate::ui::mini::{self, Sketch, WIDE};
use crate::ui::treemap;
use crate::ui::tween::Tween;
use crate::ui::{floppy, halftone, panel};
use chrono::{TimeZone, Utc};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::sync::Arc;

/// Smallest area drawn (the tab bar takes one more row).
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 20;
/// The list grows no wider: the eye would lose the row on its way to the
/// numbers.
const LIST_W: i32 = 120;
/// From here the map fits beside the list.
const MAP: (i32, i32) = (92, 24);
/// The list counts the files from this width.
const FILES_W: i32 = 56;
/// Frames a second of a running scan, and of what lasts an instant.
const SCAN_FPS: f64 = 10.0;
const QUICK_FPS: f64 = 30.0;
/// A scan ends all at once, often from its half: the time the floppy takes to
/// fill in what was left, in seconds. The new list does not wait for it.
const CLOSING: f64 = 0.2;
/// How far behind the scan's own count the one on screen goes, in seconds, to
/// move and not jump.
const EASE: f64 = 0.15;
/// Days in the table of free space.
const DAYS: i64 = 7;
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
    /// The map's boxes, the place of each on it and its first line.
    tiles: Vec<(treemap::View, Range<usize>)>,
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
    /// It was asked to for Home.
    told: bool,
    layout: RefCell<Layout>,
    /// The map changes, and the part of it that was on screen before.
    turn: Tween,
    from: From,
    /// The animation clock, for a running scan.
    clock: f64,
    /// How far the scan is on screen, in %.
    done: Option<f64>,
    closing: Closing,
}

/// The end of a scan, for the eye.
#[derive(Debug)]
struct Closing {
    fill: Tween,
    /// Where it was, in %, and its last count.
    from: f64,
    last: Walking,
}

impl Default for Closing {
    fn default() -> Closing {
        Closing {
            fill: Tween::lasting(CLOSING),
            from: 0.0,
            last: Walking::default(),
        }
    }
}

/// Where the map comes from.
#[derive(Clone, Debug, Default, PartialEq)]
enum From {
    /// Another map: this one takes its place, dot by dot.
    #[default]
    Other,
    /// The box of the folder just opened, on the map it was in.
    Box(treemap::View),
    /// The folder of this name, which filled the map.
    Inside(String),
    /// The floppy of a scan that ended.
    Floppy,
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

    /// Seconds between the frames it needs now, if it needs any.
    pub fn frames(&self) -> Option<f64> {
        if self.turn.running() || self.closing.fill.running() {
            return Some(1.0 / QUICK_FPS);
        }
        self.scanning().then_some(1.0 / SCAN_FPS)
    }

    /// Moves what moves to clock time `t`.
    pub fn animate(&mut self, t: f64) {
        let passed = (t - self.clock).clamp(0.0, 0.5);
        self.clock = t;
        self.turn.step(t);
        if self.closing.fill.running() {
            self.closing.fill.step(t);
            let from = self.closing.from;
            self.done = Some(from + (100.0 - from) * self.closing.fill.part());
            if !self.closing.fill.running() {
                self.done = None;
                self.change(From::Floppy);
                self.turn.step(t);
            }
        } else if let Some(p) = self.progress() {
            let at = self.done.unwrap_or(0.0);
            // never back, even if the count to reach was corrected
            self.done = Some(at + (p - at).max(0.0) * (1.0 - (-passed / EASE).exp()));
        }
    }

    /// The scan the screen shows: the one running, or the end of the last.
    fn on_floppy(&self) -> Option<Walking> {
        let closing = self.closing.fill.running().then_some(self.closing.last);
        self.walking.or(closing)
    }

    fn change(&mut self, from: From) {
        self.from = from;
        self.turn.start();
    }

    /// It was just opened and has nothing to show yet.
    pub fn waiting(&self) -> bool {
        self.found.is_none()
    }

    /// What the last scan found of each kind, in bytes, the largest first.
    pub fn kinds(&self) -> Vec<u64> {
        let mut all = self.scan().map_or(Vec::new(), |s| s.kinds.to_vec());
        all.retain(|&b| b > 0);
        all.sort_by_key(|&b| std::cmp::Reverse(b));
        all
    }

    pub fn scanning(&self) -> bool {
        self.walking.is_some()
    }

    /// What the disk's thread has to be told, once.
    pub fn order(&mut self) -> Option<Ask> {
        self.order.take()
    }

    /// Home needs the last scan too, but once is enough.
    pub fn due_at_home(&mut self) -> bool {
        self.waiting() && !std::mem::replace(&mut self.told, true)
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
                let last = self.walking.take();
                if let Some(last) = last.filter(|_| matches!(end, End::Saved | End::Unsaved(_))) {
                    self.closing.last = last;
                    self.closing.from = self.done.unwrap_or(0.0);
                    self.closing.fill.start();
                } else {
                    self.done = None;
                }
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
            self.done = None;
            self.closing = Closing::default();
            Ask::Scan
        });
        Action::Redraw
    }

    fn turn(&mut self, by: isize) -> Action {
        let at = self.view as usize;
        match at.checked_add_signed(by).and_then(|i| View::ALL.get(i)) {
            Some(&v) => {
                self.set_view(v);
                Action::Redraw
            }
            None => Action::None,
        }
    }

    fn set_view(&mut self, v: View) {
        if self.view != v {
            self.view = v;
            self.change(From::Other);
        }
    }

    fn set_period(&mut self, p: Period) -> Action {
        if self.period != p {
            self.change(From::Other);
        }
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
                let at = self.at[View::Folders as usize];
                let layout = self.layout.borrow();
                let tile = layout.tiles.iter().find(|t| t.1.contains(&at));
                let from = tile.map_or(From::Other, |t| From::Box(t.0));
                drop(layout);
                self.change(from);
                self.path.push(name);
                self.at[View::Folders as usize] = 0;
            }
            Row::Grew(b) => {
                let (mut path, file) = (b.path.clone(), b.file);
                let name = if file { path.pop() } else { None };
                self.path = path;
                self.set_view(View::Folders);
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
            let mut from = self.path.split_off(level);
            self.select_name(&from[0]);
            self.change(From::Inside(from.swap_remove(0)));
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
            Some(Hit::View(v)) => self.set_view(v),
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

    /// The free space now and on the days before, as many as `room` lines
    /// take. Nothing when there is no day to compare with.
    fn days(&self, space: Option<Space>, now: i64, room: i32) -> Vec<Option<u64>> {
        let before = space::days_before(&self.space, now, DAYS.min(i64::from(room) - 1));
        let known = before.iter().rposition(Option::is_some);
        match (space, known) {
            (Some(s), Some(last)) => std::iter::once(Some(s.available))
                .chain(before[..=last].iter().copied())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The always-on-top window: how full the disk is, and what fills it.
    pub fn mini(&self, ctx: &FrameCtx, hw: &Hardware) -> Sketch {
        let now = ctx.now.timestamp();
        let space = hw.fresh(now).and_then(|s| s.space);
        let mut m = Sketch::new(ctx.theme.roles(), false);
        let (dim, soft, fg) = (m.ink(Role::Dim), m.soft(), m.ink(Role::Fg));
        let used = space.and_then(used_percent);
        let role = used.map_or(Role::Dim, full);
        let figure = used.map_or(DASH.into(), |p| format!("{p:.0}%"));
        let ink = m.ink(role).bold();
        m.text(0.0, 27.4, &figure, ink.sized(mini::BIG));
        let x = m.text_to(WIDE, 12.2, "libres", dim) - mini::ADVANCE;
        let free = space.map_or(DASH.into(), |s| size(s.available));
        m.text_to(x, 12.2, &free, ink);
        if self.scanning() {
            let far = self.progress().map(|p| format!(" ~{p:.0} %"));
            let text = format!("Escaneando{}", far.unwrap_or_default());
            m.text_to(WIDE, 31.2, &text, m.ink(Role::Info));
        } else {
            let x = m.text_to(WIDE, 31.2, "desde ayer", dim) - mini::ADVANCE;
            let more = self.since_yesterday(space, now);
            let ink = if more.is_some() { fg } else { dim };
            m.text_to(x, 31.2, &more.map_or(DASH.into(), signed), ink);
        }

        // the kinds by themselves, then the rest together, then what is free
        const NAMED: usize = 4;
        let mut kinds: Vec<(Kind, u64)> = self.scan().map_or(Vec::new(), |s| {
            let all = Kind::ALL.into_iter().zip(s.kinds);
            all.filter(|k| k.1 > 0).collect()
        });
        kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        let mut parts: Vec<u64> = kinds.iter().take(NAMED).map(|k| k.1).collect();
        parts.push(kinds.iter().skip(NAMED).map(|k| k.1).sum());
        if kinds.is_empty() {
            parts = space.map_or(vec![0], |s| vec![s.total.saturating_sub(s.free)]);
        }
        parts.push(space.map_or(0, |s| s.available));
        // The largest would leave no room for the others: this brings them
        // closer. The figures under it are exact.
        let eased: Vec<f32> = parts.iter().map(|&b| (b as f32).powf(0.84)).collect();
        let all = eased.iter().sum::<f32>().max(1.0);
        let shade = |i: usize| (0.5 - 0.08 * i as f64).max(0.2);
        let mut x = 0.0;
        for (i, part) in eased.iter().enumerate() {
            let w = part / all * (WIDE + 1.8);
            let ink = if i + 1 == eased.len() {
                m.shade(Role::Off, 0.55)
            } else {
                m.shade(role, shade(i))
            };
            if w > 2.4 {
                m.block((x, 42.0, w - 1.8, 14.0), 3.0, ink);
            }
            x += w;
        }

        const FOOT: f32 = 78.5;
        let small = dim.sized(mini::SMALL);
        let Some(scan) = self.scan() else {
            m.text(0.0, FOOT, "sin escanear", small);
            return m;
        };
        let at = when(scan.at, ctx);
        let end = m.text_to(WIDE, FOOT, at.trim_start_matches("hoy "), small);
        // as many names as there is room for
        let mut x = 0.0;
        for (i, (kind, bytes)) in kinds.iter().take(NAMED).enumerate() {
            let (name, value) = (kind.short(), size_short(*bytes));
            let gap = 4.0;
            let long = 10.0 + mini::width(name, mini::SMALL) + gap;
            if x + long + mini::width(&value, mini::SMALL) + gap > end {
                break;
            }
            let ink = m.shade(role, shade(i) + 0.15);
            m.block((x, 71.0, 6.0, 6.0), 1.5, ink);
            let after = m.text(x + 10.0, FOOT, name, small) + gap;
            x = m.text(after, FOOT, &value, soft.sized(mini::SMALL)) + 9.0;
        }
        m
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
        // two lines of notes under the sections, where there is room for them
        let notes = if h >= 24 { 2 } else { 1 };
        // the sections' first row and last, edges included
        let (top, bottom) = (4, h - 2 - notes);
        // the list keeps what it needs, the map gets the rest
        let floppy = self.on_floppy().is_some();
        let map = w >= MAP.0 && h >= MAP.1 && (self.scan().is_some() || floppy);
        let (lw, wide) = if map {
            let share = if self.view == View::Growth { 50 } else { 45 };
            (((w - 4) * share / 100).clamp(40, 64), w - 4)
        } else {
            let all = (w - 4).min(LIST_W);
            (all, all)
        };
        let space = hw.fresh(ctx.now.timestamp()).and_then(|s| s.space);
        p.space(self, space, wide);
        p.state(self, 3, wide);
        let mut room = bottom - top - 3;
        let days = if map {
            let spare = room - self.rows().len() as i32;
            self.days(space, ctx.now.timestamp(), spare - 3)
        } else {
            Vec::new()
        };
        if !days.is_empty() {
            let used = days.len() as i32 + 3;
            room -= used;
            p.panel((1, bottom + 1 - used, lw + 2, used));
            p.free(&days, bottom + 2 - used, lw);
        }
        p.panel((1, top, lw + 2, room + 4));
        let x = p.views(self, top + 1);
        p.list(self, top + 2, lw, room);
        if map {
            let left = lw + 4;
            p.panel((left, top, w - 1 - left, bottom + 1 - top));
            let title = if floppy { "Escaneo" } else { "Mapa" };
            let x = p.text_b(left + 2, top + 1, title, Role::Fg);
            p.about(self, x + 2, top + 1, w - 3);
        } else {
            p.about(self, x + 1, top + 1, 2 + lw - 1);
        }
        p.notes(self, h - 1 - notes, notes, wide, lw < FILES_W);
        p.keys(self, w, h);
        let mut layout = p.layout;
        if map {
            let x = lw + 5;
            let place = Rect::new(
                area.x + x as u16,
                area.y + top as u16 + 2,
                (w - 2 - x) as u16,
                (bottom - top - 2) as u16,
            );
            let (roles, k) = (ctx.theme.roles(), self.turn.k());
            let wipe = k < 1.0 && matches!(self.from, From::Other | From::Floppy);
            let ended = wipe && self.from == From::Floppy;
            let buf = f.buffer_mut();
            let all = (0, 0, i32::from(place.width), i32::from(place.height));
            if floppy || ended {
                let done = self.done.or_else(|| self.progress());
                let done = if ended {
                    Some(1.0)
                } else {
                    done.map(|p| p / 100.0)
                };
                floppy::draw(&mut Canvas::new(buf, place), all, roles, done, self.clock);
            }
            if !floppy {
                // what the map has not reached yet, from the first corner to
                // the last
                let (w, h) = (f64::from(place.width), f64::from(place.height));
                let far = |p: &Position| {
                    let (x, y) = (f64::from(p.x - place.x), f64::from(p.y - place.y));
                    (x + 2.0 * y) / (w + 2.0 * h) > k
                };
                let old: Vec<_> = place
                    .positions()
                    .filter(|p| wipe && far(p))
                    .map(|p| (p, buf[p].clone()))
                    .collect();
                if ended {
                    let blank = Style::default().bg(roles.layer(1));
                    Canvas::new(buf, place).fill(0, 0, all.2, all.3, ' ', blank);
                }
                let mut m = Map {
                    c: Canvas::new(buf, place),
                    roles,
                    w: all.2,
                    h: all.3,
                };
                m.draw(self, place, &mut layout);
                for (p, cell) in old {
                    buf[p] = cell;
                }
            }
        }
        *self.layout.borrow_mut() = layout;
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

/// `334 GB`: no decimals where they say nothing.
fn size_short(b: u64) -> String {
    match b as f64 / f64::from(1 << 30) {
        gb if gb >= 10.0 => format!("{gb:.0} GB"),
        _ => size(b),
    }
}

/// `+14.0 GB`, `−320 MB`.
fn signed(bytes: i64) -> String {
    let text = size(bytes.unsigned_abs());
    match bytes {
        _ if text == "0 MB" => text,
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

/// The map of what the list has.
struct Map<'a> {
    c: Canvas<'a>,
    roles: Roles,
    w: i32,
    h: i32,
}

/// What a box says of itself.
struct Label {
    name: String,
    lines: Vec<(String, Role)>,
    /// A folder of the scan, whose own map goes inside.
    folder: Option<usize>,
}

impl Map<'_> {
    fn st(&self, r: Role) -> Style {
        Style::default().fg(self.roles.get(r))
    }

    fn draw(&mut self, d: &Disk, place: Rect, layout: &mut Layout) {
        let Some(scan) = d.scan() else {
            return;
        };
        let rows = d.rows();
        let weight = |r: &Row| match *r {
            Row::Node(j) => scan.nodes[j].bytes,
            Row::Rest(b) | Row::Kind(_, b) => b,
            Row::Grew(b) => b.grew,
        };
        // "lo demás" is last in the list, and has its own place here
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(weight(&rows[i])), i));
        let weights: Vec<f64> = order.iter().map(|&i| weight(&rows[i]) as f64).collect();
        let total = weights.iter().sum::<f64>().max(1.0);
        let tiles = treemap::tiles(&weights, self.w, self.h);

        let k = d.turn.k();
        let from = match &d.from {
            From::Box(v) => Some(treemap::inside(*v)),
            From::Inside(name) => tiles.iter().find_map(|t| {
                let row = rows.get(order[t.of.start])?;
                let it = matches!(*row, Row::Node(j) if scan.nodes[j].name == *name);
                it.then(|| treemap::view_of(t, self.w, self.h))
            }),
            From::Other | From::Floppy => None,
        };
        let view = from.map_or(treemap::ALL, |v| treemap::between(v, treemap::ALL, k));

        let at = d.at[d.view as usize].min(rows.len().saturating_sub(1));
        for t in &tiles {
            let of = &order[t.of.clone()];
            let on = of.contains(&at);
            let bytes: f64 = weights[t.of.clone()].iter().sum();
            let label = match of {
                [i] => label(d, scan, &rows[*i], bytes / total, t.w - 4),
                _ => Label {
                    name: format!("{} más", of.len()),
                    lines: vec![(size(bytes as u64), Role::Dim)],
                    folder: None,
                },
            };
            let (x, y, w, h) = treemap::seen(t, view, self.w, self.h);
            self.tile((x, y, w, h), &label, bytes / total, on, scan);
            // what a click reaches: the box where it ends
            let rect = Rect::new(
                place.x + t.x as u16,
                place.y + t.y as u16,
                t.w as u16,
                t.h as u16,
            );
            let row = if on { at } else { of[0] };
            layout.hits.push((rect, Hit::Row(row)));
            let home = treemap::view_of(t, self.w, self.h);
            let (first, last) = (of[0], of[of.len() - 1]);
            layout
                .tiles
                .push((home, first.min(last)..first.max(last) + 1));
        }
    }

    /// One box: its name and figures, and either its own map or dots, denser
    /// the larger its share.
    fn tile(
        &mut self,
        (x, y, w, h): (i32, i32, i32, i32),
        label: &Label,
        share: f64,
        on: bool,
        scan: &Scan,
    ) {
        let (at, under) = ((x, y, w, h), self.roles.layer(1));
        let ground = if on {
            let two = self.roles.chosen_box();
            panel::rimmed(&mut self.c, at, two, under);
            two.1
        } else {
            let ground = self.roles.layer(2);
            panel::draw(&mut self.c, at, ground, under);
            ground
        };
        let room = (w - 4).max(0) as usize;
        if room == 0 || h < 3 {
            return;
        }
        let name = if on { Role::Accent } else { Role::Fg };
        let name = self.st(name).add_modifier(Modifier::BOLD);
        let put = |c: &mut Canvas, row: i32, text: &str, st: Style| {
            c.text(x + 1, y + row, &format!(" {} ", fit(text, room)), st);
        };
        put(&mut self.c, 1, &label.name, name);
        let fits = (h - 3).max(0) as usize;
        // a box of one line has its size at the right
        if let (0, Some((text, role))) = (fits, label.lines.first()) {
            let size = text.split(" · ").next().unwrap_or(text);
            let n = size.chars().count() as i32;
            if label.name.chars().count() as i32 + n + 2 <= w - 4 {
                let st = self.st(*role);
                self.c.text(x + w - 2 - n, y + 1, size, st);
            }
        }
        for (row, (text, role)) in (2..).zip(label.lines.iter().take(fits)) {
            if text.chars().count() <= room {
                let st = self.st(*role);
                put(&mut self.c, row, text, st);
            }
        }
        let used = 2 + label.lines.len().min(fits) as i32;
        let rest = (x + 1, y + used, w - 2, h - used - 1);
        let inside = label
            .folder
            .is_some_and(|folder| self.inner(scan, folder, rest, 1, (ground, self.roles.layer(2))));
        if !inside {
            self.dots(rest, share, ground);
        }
    }

    /// The ground of what has nothing more to show, a cell from its edges.
    fn dots(&mut self, (x, y, w, h): (i32, i32, i32, i32), share: f64, ground: Color) {
        let ink = mix(ground, self.roles.get(Role::Off), 0.55);
        let glyph = halftone::dot(0.15 + 0.5 * share);
        let st = Style::default().fg(ink);
        self.c.fill(x + 1, y, w - 2, h, glyph, st);
    }

    /// The boxes in a folder's box: what is in it, without figures, and in
    /// the large ones what is in those. False when there is no room for them.
    fn inner(
        &mut self,
        scan: &Scan,
        folder: usize,
        (x, y, w, h): (i32, i32, i32, i32),
        depth: i32,
        // what is under the boxes, and the layer they are one above
        (under, layer): (Color, Color),
    ) -> bool {
        if w < 2 * treemap::MIN.0 * depth || h <= treemap::MIN.1 * depth || depth > 3 {
            return false;
        }
        let mut nodes: Vec<usize> = scan.children(folder).collect();
        nodes.sort_by_key(|&i| (std::cmp::Reverse(scan.nodes[i].bytes), i));
        let mut weights: Vec<f64> = nodes.iter().map(|&i| scan.nodes[i].bytes as f64).collect();
        let rest = scan.nodes[folder].bytes as f64 - weights.iter().sum::<f64>();
        let at = weights.partition_point(|&v| v >= rest);
        if rest > 0.0 {
            weights.insert(at, rest);
            nodes.insert(at, usize::MAX);
        }
        let whole = weights.iter().sum::<f64>().max(1.0);
        // between the box's own name and what is dim: its ground is lighter
        let text = mix(self.roles.get(Role::Dim), self.roles.get(Role::Fg), 0.3);
        let text = Style::default().fg(text);
        // the same whether the box they are in is chosen or not
        let ground = self.roles.above(layer, 1.2);
        let tiles = treemap::tiles(&weights, w, h);
        for t in &tiles {
            let all = (x + t.x, y + t.y, t.w, t.h);
            panel::draw(&mut self.c, all, ground, under);
            let of = &nodes[t.of.clone()];
            let name = match of {
                [usize::MAX] => "lo demás".into(),
                [i] => scan.nodes[*i].name.clone(),
                _ => format!("{} más", of.len()),
            };
            let name = fit(&name, (t.w - 4).max(0) as usize);
            self.c
                .text(x + t.x + 1, y + t.y + 1, &format!(" {name} "), text);
            let place = (x + t.x + 1, y + t.y + 2, t.w - 2, t.h - 3);
            let inside = matches!(of, [i] if *i != usize::MAX
                && self.inner(scan, *i, place, depth + 1, (ground, ground)));
            if !inside {
                let share = weights[t.of.clone()].iter().sum::<f64>() / whole;
                self.dots(place, share, ground);
            }
        }
        !tiles.is_empty()
    }
}

/// `room`: the cells of a line.
fn label(d: &Disk, scan: &Scan, row: &Row, share: f64, room: i32) -> Label {
    let percent = format!("{:.1} %", 100.0 * share);
    let plain = |name: String, bytes: u64, role: Role| Label {
        name,
        lines: vec![(size(bytes), role), (percent.clone(), Role::Dim)],
        folder: None,
    };
    match *row {
        Row::Node(j) => {
            let n = &scan.nodes[j];
            let slash = matches!(n.what, What::Folder { .. });
            let name = format!("{}{}", n.name, if slash { "/" } else { "" });
            let mut l = plain(name, n.bytes, Role::Highlight);
            // in one line, to leave its own map the rest
            let one = format!("{} · {percent}", size(n.bytes));
            if one.chars().count() as i32 <= room {
                l.lines = vec![(one, Role::Highlight)];
            }
            l.folder = slash.then_some(j);
            l
        }
        Row::Rest(b) => plain("lo demás".into(), b, Role::Dim),
        Row::Kind(k, b) => plain(k.name().into(), b, Role::Highlight),
        Row::Grew(b) => {
            let name = b.path.last().map_or("/", String::as_str);
            let mut l = plain(name.into(), b.bytes, Role::Dim);
            l.lines = vec![
                (signed(b.grew as i64), Role::Warn),
                (format!("ahora {}", size(b.bytes)), Role::Dim),
            ];
            debug_assert_eq!(d.view, View::Growth);
            l
        }
    }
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

    /// A section of the screen.
    fn panel(&mut self, at: (i32, i32, i32, i32)) {
        let (inner, outer) = (self.roles.layer(1), self.roles.layer(0));
        panel::draw(&mut self.c, at, inner, outer);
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
        let of = format!(" · {} de {} GB", gib(used), gib(s.total));
        let free = format!("{} libres", size(s.available));
        let end = self.right(2 + w, 1, &free, Role::Fg);
        let day = d.since_yesterday(space, self.ctx.now.timestamp());
        let day = match day.map(signed) {
            None => format!(" · {DASH} desde ayer"),
            Some(d) if d == "0 MB" => " · igual que ayer".into(),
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
        if let Some(walking) = d.on_floppy() {
            // it moves, so that nobody takes it for stopped
            const DOTS: [&str; 8] = ["⣷", "⣯", "⣟", "⡿", "⢿", "⣻", "⣽", "⣾"];
            let dots = DOTS[(d.clock * SCAN_FPS) as usize % DOTS.len()];
            self.text(2, y, dots, Role::Highlight);
            let x = self.text_b(4, y, "Escaneando", Role::Info);
            let text = match d.done.or_else(|| d.progress()) {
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

    /// The three views; returns the column after them.
    fn views(&mut self, d: &Disk, y: i32) -> i32 {
        let mut x = 2;
        for v in View::ALL {
            let label = format!(" {} ", v.name());
            let n = label.chars().count() as i32;
            let st = if v == d.view {
                self.st(Role::Accent)
                    .bg(self.roles.chosen())
                    .add_modifier(Modifier::BOLD)
            } else {
                self.st(Role::Dim)
            };
            self.c.text(x, y, &label, st);
            self.hit(x, y, n, Hit::View(v));
            x += n + 1;
        }
        x
    }

    /// What the view on screen is about, up to the column `end`: its folder,
    /// or how far back it looks.
    fn about(&mut self, d: &Disk, x: i32, y: i32, end: i32) {
        match d.view {
            View::Folders if d.scan().is_some() => self.path(d, x, y, end),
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
        let files = if d.view == View::Folders && w >= FILES_W {
            12
        } else {
            0
        };
        let share = if grown { 0 } else { 7 };
        let bar = if grown { 0 } else { bar };
        let (size_w, grew_w) = (11, if grown { 11 } else { 0 });
        let title = match d.view {
            View::Folders => "Nombre",
            View::Kinds => "Tipo",
            View::Growth => "Carpeta",
        };
        if grown && rows.is_empty() {
            let text = match d.growth() {
                None => "hace falta otro escaneo, de otro día, para comparar",
                Some(_) => "nada creció 1 MB o más",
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
                let st = Style::default().bg(self.roles.chosen());
                self.c.fill(2, ry, w, 1, ' ', st);
                self.text_b(2, ry, "►", Role::Accent);
                self.text_b(end - 1, ry, "◄", Role::Accent);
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

    /// The free space now and at this time of the days before: a line each,
    /// and what it changed since the one under it.
    fn free(&mut self, days: &[Option<u64>], y: i32, w: i32) {
        let end = 2 + w;
        self.text_b(3, y, "Espacio libre", Role::Fg);
        self.right(end - 1, y, "en un día", Role::Dim);
        let most = days.iter().flatten().copied().max().unwrap_or(0).max(1);
        // the name, the bar, the size and the change
        let (name_w, size_w, change_w) = (12, 10, 11);
        let bar = w - 2 - name_w - size_w - change_w;
        for (i, day) in days.iter().enumerate() {
            let ry = y + 1 + i as i32;
            let name = match i {
                0 => "ahora".into(),
                1 => "ayer".into(),
                n => format!("hace {n} días"),
            };
            self.text(3, ry, &name, if i == 0 { Role::Fg } else { Role::Dim });
            let Some(free) = *day else {
                self.text(3 + name_w, ry, "sin datos", Role::Dim);
                continue;
            };
            let role = if i == 0 {
                Role::Accent
            } else {
                Role::ChartFill
            };
            self.bar(3 + name_w, ry, bar, free as f64 / most as f64, role);
            self.right(end - 1 - change_w, ry, &size(free), Role::Fg);
            if let Some(Some(before)) = days.get(i + 1) {
                let change = free as i64 - *before as i64;
                let role = match change {
                    c if c.abs() < 1 << 30 => Role::Dim,
                    c if c < 0 => Role::Warn,
                    _ => Role::Ok,
                };
                self.right(end - 1, ry, &signed(change), role);
            }
        }
    }

    /// Under the list: what the sizes are, against what is really in use, or
    /// since when it grew; and what the scans take.
    fn notes(&mut self, d: &Disk, y: i32, lines: i32, w: i32, files: bool) {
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
            let text = format!("{n} {what} · {mib:.1} MB");
            self.text(2, y + 1, &text, Role::Dim);
            // the list beside the map has no room for them
            if files
                && let Some(Row::Node(j)) = d.rows().get(d.at[d.view as usize])
                && let What::Folder { files } = s.nodes[*j].what
            {
                let name = fit(&s.nodes[*j].name, 24);
                let text = format!("{name}/ · {} archivos", thousands(files));
                self.right(2 + w, y + 1, &text, Role::Dim);
            }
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
        assert_eq!(signed(14 << 30), "+14.0 GB");
        assert_eq!(signed(-(320 << 20)), "−320 MB");
        assert_eq!(signed(-4096), "0 MB");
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
