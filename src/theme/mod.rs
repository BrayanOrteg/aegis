//! Semantic color roles (R6): one role table, two palettes.
//!
//! Nothing in the UI names a concrete color; the UI asks for a `Role`. That is
//! what keeps `c` (dynamic ↔ fixed) a single-field change and keeps the two
//! palettes honest — a role missing from the dms file falls back to the fixed
//! palette instead of rendering nothing.

pub mod color;
pub mod dms;
pub mod palette;

use ratatui::style::Color;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Bg,
    Fg,
    Dim,
    Accent,
    Ok,
    Warn,
    Critical,
    ChartFill,
    /// Data at rest: the idle band, plain series (cyan in the fixed palette).
    Info,
    /// A lit thing: a bulb, the medium band, a highlight (yellow).
    Highlight,
    /// Box lines and grid rules.
    Border,
    /// A switched-off thing: dark, but still visible on `Bg`.
    Off,
}

/// How many roles there are; `Roles` is an array of this length.
pub const N_ROLES: usize = 12;

impl Role {
    pub const ALL: [Role; N_ROLES] = [
        Role::Bg,
        Role::Fg,
        Role::Dim,
        Role::Accent,
        Role::Ok,
        Role::Warn,
        Role::Critical,
        Role::ChartFill,
        Role::Info,
        Role::Highlight,
        Role::Border,
        Role::Off,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Role::Bg => "bg",
            Role::Fg => "fg",
            Role::Dim => "dim",
            Role::Accent => "accent",
            Role::Ok => "ok",
            Role::Warn => "warn",
            Role::Critical => "critical",
            Role::ChartFill => "chart_fill",
            Role::Info => "info",
            Role::Highlight => "highlight",
            Role::Border => "border",
            Role::Off => "off",
        }
    }

    pub(crate) fn idx(self) -> usize {
        self as usize
    }
}

/// A complete role table. Indexed by `Role` so `dump` and the dms overlay are
/// a loop instead of a dozen copy-pasted arms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Roles([Color; N_ROLES]);

impl Roles {
    pub const fn new(c: [Color; N_ROLES]) -> Self {
        Roles(c)
    }

    pub fn get(self, r: Role) -> Color {
        self.0[r.idx()]
    }

    pub fn set(&mut self, r: Role, c: Color) {
        self.0[r.idx()] = c;
    }

    /// The ground of a section `n` levels above the screen's own (0).
    pub fn layer(self, n: usize) -> Color {
        self.above(self.get(Role::Bg), n.min(5) as f64)
    }

    /// The ground of what is on `under`, `n` levels up. A level is as easy to
    /// see in any palette, however light its `Off` is.
    pub fn above(self, under: Color, n: f64) -> Color {
        let (bg, off) = (self.get(Role::Bg), self.get(Role::Off));
        let level = 0.052 / color::apart(bg, off).max(0.052);
        color::mix(under, off, (level * n).min(0.9))
    }

    /// The ground of a chosen line, on any layer.
    pub fn chosen(self) -> Color {
        self.tinted(0.24)
    }

    /// A chosen box, in two fixed tones: its rim, and the ground inside it.
    /// What is in the box keeps its own layers, so the accent never piles up.
    pub fn chosen_box(self) -> (Color, Color) {
        (self.tinted(0.44), self.tinted(0.14))
    }

    fn tinted(self, k: f64) -> Color {
        color::mix(self.get(Role::Bg), self.get(Role::Accent), k)
    }

    pub fn iter(self) -> impl Iterator<Item = (Role, Color)> {
        Role::ALL.into_iter().map(move |r| (r, self.get(r)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Fixed,
    Dynamic,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Fixed => "fixed",
            Mode::Dynamic => "dynamic",
        }
    }
}

pub struct Theme {
    pub path: PathBuf,
    fixed: Roles,
    dynamic: Option<Roles>,
    /// bit i set = role i came from the dms file (read, or derived from its
    /// colors), not the fixed fallback
    dynamic_src: u16,
    mode: Mode,
    mtime: Option<SystemTime>,
}

impl Theme {
    pub fn load(path: impl Into<PathBuf>) -> Theme {
        let mut t = Theme {
            path: path.into(),
            fixed: palette::FIXED,
            dynamic: None,
            dynamic_src: 0,
            mode: Mode::Fixed,
            mtime: None,
        };
        t.refresh();
        t
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn roles(&self) -> Roles {
        match (self.mode, self.dynamic) {
            (Mode::Dynamic, Some(d)) => d,
            _ => self.fixed,
        }
    }

    /// R6: dynamic ↔ fixed. No-op when no dms palette has ever parsed, so a
    /// broken file cannot leave the app in an empty dynamic mode.
    pub fn toggle(&mut self) {
        if self.dynamic.is_some() {
            self.mode = match self.mode {
                Mode::Dynamic => Mode::Fixed,
                Mode::Fixed => Mode::Dynamic,
            };
        }
    }

    /// Start in the fixed palette even when a dms file parsed: aegis opens
    /// in its own neon colours, and `c` brings the desktop's in.
    pub fn start_fixed(&mut self) {
        self.mode = Mode::Fixed;
    }

    /// Re-read only when the mtime changed; the next tick is the retry.
    /// Returns true when the visible role table changed.
    pub fn refresh(&mut self) -> bool {
        let mt = std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok();
        if mt.is_some() && mt == self.mtime {
            return false;
        }
        self.mtime = mt;
        self.reload()
    }

    /// Forced re-read. A torn or unreadable file keeps the last good palette
    /// and never panics (test 6); a missing file likewise keeps it. A file that
    /// parses but carries not one usable color is ignored: adopting it would
    /// swap a good palette for the fallback on a half-written-but-valid JSON.
    pub fn reload(&mut self) -> bool {
        let before = self.roles();
        if let Ok(text) = std::fs::read_to_string(&self.path)
            && let Some((roles, src)) = dms::parse(&text)
            && src != 0
        {
            let first = self.dynamic.is_none();
            self.dynamic = Some(roles);
            self.dynamic_src = src;
            if first {
                self.mode = Mode::Dynamic;
            }
        }
        self.roles() != before
    }

    /// `role = #hex (source)` lines, the `--dump-theme` contract.
    pub fn dump(&self) -> String {
        let mut s = format!("mode = {}\n", self.mode.label());
        if self.dynamic.is_some() {
            s.push_str(&format!("file = {}\n", self.path.display()));
        }
        for (r, c) in self.roles().iter() {
            let from_dms = self.mode == Mode::Dynamic && self.dynamic_src & (1 << r.idx()) != 0;
            s.push_str(&format!(
                "{} = {} ({})\n",
                r.name(),
                to_hex(c),
                if from_dms { "dms" } else { "fixed" }
            ));
        }
        s
    }
}

fn to_hex(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        other => format!("{other:?}"),
    }
}
