//! The main screen, after `smart-home-panel` (ascii-magic-art, MIT, see
//! `vendor/ascii-magic/`): the rooms are the PC's measured parts, the
//! thermostat is today against your average day, the device row is the
//! meter's state, and the energy graph is the real power of the last minutes
//! with a ripple that says how hard the machine works right now.
//!
//! Pure drawing: `draw` takes a `PanelData` and paints a `Buffer`; nothing
//! here reads a file or a clock.

use crate::hw;
use crate::screen::Range;
use crate::theme::{Role, Roles};
use crate::ui::halftone;
use crate::ui::kit::{Canvas, Line, fit};
use crate::ui::mini::{self, Sketch, Type};
use crate::ui::wave::{Band, Bands, ripple};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::stats::Totals;

/// Smallest terminal the panel draws in.
pub const MIN_W: u16 = 40;
pub const MIN_H: u16 = 10;
/// Seconds of power the wave spans.
pub const WAVE_S: f64 = 300.0;
/// Seconds between two samples past which the line is broken (R1).
const MAX_DT: f64 = 15.0;
/// CUJ 1: past this the age turns to a warning, past `STALE_S` the numbers
/// are stale.
pub const AGE_WARN_S: i64 = 15;
pub const STALE_S: i64 = 30;

/// Where the numbers come from right now.
#[derive(Clone, Debug, PartialEq)]
pub enum Feed {
    /// The source cannot be read; the text says why.
    NoSource(String),
    /// The file is there but holds no row yet.
    Collecting,
    /// Seconds since the newest row.
    Live(i64),
}

/// Everything the panel shows. Built by `Live::data`, so a snapshot with a
/// fixed clock pins the whole screen.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelData {
    pub feed: Feed,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    /// `None` when either part is unknown: a partial sum would be a lie.
    pub total: Option<f64>,
    pub profile: Option<String>,
    /// `(t, cpu, gpu)` of the last minutes, oldest first.
    pub series: Vec<(i64, Option<f64>, Option<f64>)>,
    /// Now, with its fraction, so the wave scrolls smoothly between samples.
    pub now: f64,
    /// The animation clock (seconds, any origin).
    pub t: f64,
    /// Today's peak: watts and local `HH:MM`.
    pub peak: Option<(f64, String)>,
    /// Share of today measured, 0–1.
    pub coverage: Option<f64>,
    pub totals: Totals,
    /// Money for today / week / month / projection, when there is a tariff.
    pub money: [Option<String>; 4],
    /// `marginal $900/kWh`, when there is a tariff.
    pub rate: Option<String>,
    /// `p` switches the rate.
    pub two_rates: bool,
    /// `sáb 6 dic · 19:42`.
    pub clock: String,
    pub bands: Bands,
}

/// What a click on the panel opens.
pub type Hits = Vec<(Rect, Hit)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// A range, on the calendar.
    Open(Range),
    /// The price: its form.
    Price,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The original's layout: six tiles, the consumption box, the meter row
    /// and the wave (≥ 92×26).
    Full,
    /// Three tiles, a text block, the wave (≥ 60×18).
    Compact,
    /// Three lines and the wave (≥ 40×10).
    Minimal,
    Refuse,
}

pub fn kind(w: u16, h: u16) -> Kind {
    if w >= 92 && h >= 26 {
        Kind::Full
    } else if w >= 60 && h >= 18 {
        Kind::Compact
    } else if w >= MIN_W && h >= MIN_H {
        Kind::Minimal
    } else {
        Kind::Refuse
    }
}

/// Paint the panel into `area`; returns the clickable rows.
pub fn draw(buf: &mut Buffer, area: Rect, d: &PanelData, roles: Roles) -> Hits {
    let mut hits = Hits::new();
    let mut p = Painter {
        c: Canvas::new(buf, area),
        roles,
        origin: (area.x, area.y),
    };
    let (w, h) = (p.c.width(), p.c.height());
    p.frame(d, w, h);
    match kind(area.width, area.height) {
        Kind::Full => p.full(d, w, h, &mut hits),
        Kind::Compact => p.compact(d, w, h, &mut hits),
        Kind::Minimal => p.minimal(d, w, h, &mut hits),
        Kind::Refuse => {}
    }
    hits
}

/// The mini window: the total, its parts, today's cost and the last minutes in
/// dots.
pub fn mini(d: &PanelData, roles: Roles) -> Sketch {
    const ROWS: i32 = 4;
    const COLUMNS: usize = 30;
    let live = matches!(d.feed, Feed::Live(a) if a < STALE_S);
    let mut m = Sketch::new(roles, !live);
    let dim = m.ink(Role::Dim);
    let role = |w: Option<f64>| w.map_or(Role::Dim, |w| d.bands.band(w).role());
    let total = d.total.filter(|_| live);
    // smaller than the others': it is the longest, `55.1W`
    let figure = m.ink(role(total)).bold().sized(1.65);
    m.text(0.0, 25.5, &watts(total).replace(' ', ""), figure);
    for (x, name, part) in [(100.0, "CPU", d.cpu), (192.0, "GPU", d.gpu)] {
        let (part, end) = (part.filter(|_| live), x + 78.0);
        m.text(x, 11.2, name, dim);
        let value = part.map_or("—".into(), |w| format!("{w:.0} W"));
        m.text_to(end, 11.2, &value, m.ink(role(part)));
        let share = part.zip(total.filter(|t| *t > 0.0)).map(|(w, t)| w / t);
        m.meter(x + 1.0, 17.0, 75.0, share, role(part));
    }
    // without a tariff there is no money to tell
    let today = d.money[0].clone().unwrap_or_else(|| kwh(d.totals.today));
    let x = m.text(100.0, 38.2, "Hoy", dim) + mini::ADVANCE;
    let known = d.totals.today.is_some();
    let ink = m.ink(if known { Role::Fg } else { Role::Dim });
    m.text(x, 38.2, &today, ink.bold());

    let word = match &d.feed {
        Feed::NoSource(why) => Some((fit(why, 35), Role::Critical)),
        Feed::Collecting => Some(("esperando la primera muestra…".into(), Role::Dim)),
        Feed::Live(_) => None,
    };
    if let Some((word, role)) = word {
        let ink = Type {
            ink: roles.get(role),
            ..dim
        };
        m.text(0.0, 70.0, &word, ink.sized(mini::SMALL));
        return m;
    }
    let points = d
        .series
        .iter()
        .map(|&(t, c, g)| (t, c.zip(g).map(|(c, g)| c + g)));
    let past = hw::peaks(points, d.now as i64, WAVE_S, COLUMNS, MAX_DT);
    for (i, w) in (0..).zip(past) {
        let x = i as f32 * mini::WIDE / (COLUMNS - 1) as f32;
        let level = w.map_or(0.0, |w| d.bands.level(w).max(0.1)) * f64::from(ROWS);
        for row in 0..ROWS {
            let y = 77.5 - row as f32 * 7.8;
            let part = (level - f64::from(row)).clamp(0.0, 1.0) as f32;
            if part > 0.0 {
                m.dot(x, y, 0.8 + 2.7 * part, m.ink(role(w)).ink);
            } else {
                m.dot(x, y, 0.7, roles.get(Role::Off));
            }
        }
    }
    m
}

struct Painter<'a> {
    c: Canvas<'a>,
    roles: Roles,
    origin: (u16, u16),
}

/// `48.1 W`, `263 W`, `—`.
pub(crate) fn watts(w: Option<f64>) -> String {
    match w {
        Some(w) if w >= 100.0 => format!("{w:.0} W"),
        Some(w) => format!("{w:.1} W"),
        None => "—".into(),
    }
}

pub(crate) fn kwh(k: Option<f64>) -> String {
    match k {
        Some(k) if k >= 100.0 => format!("{k:.0} kWh"),
        Some(k) if k >= 10.0 => format!("{k:.1} kWh"),
        Some(k) => format!("{k:.2} kWh"),
        None => "—".into(),
    }
}

impl Painter<'_> {
    fn st(&self, r: Role) -> Style {
        Style::default().fg(self.roles.get(r))
    }

    fn bold(&self, r: Role) -> Style {
        self.st(r).add_modifier(Modifier::BOLD)
    }

    fn text(&mut self, x: i32, y: i32, s: &str, r: Role) {
        let st = self.st(r);
        self.c.text(x, y, s, st);
    }

    fn text_b(&mut self, x: i32, y: i32, s: &str, r: Role) {
        let st = self.bold(r);
        self.c.text(x, y, s, st);
    }

    fn hit(&self, hits: &mut Hits, x: i32, y: i32, w: i32, r: Hit) {
        if x < 0 || y < 0 || w <= 0 {
            return;
        }
        let rect = Rect::new(
            self.origin.0 + x as u16,
            self.origin.1 + y as u16,
            w as u16,
            1,
        );
        hits.push((rect, r));
    }

    /// Outer box, title, clock, and the keys along the bottom edge.
    fn frame(&mut self, d: &PanelData, w: i32, h: i32) {
        let border = self.st(Role::Border);
        self.c.boxed(0, 0, w, h, Line::Round, border);
        self.text_b(2, 0, " aegis ", Role::Accent);
        let right = format!(" {} ", d.clock);
        let rx = w - 2 - right.chars().count() as i32;
        if rx > 10 {
            self.text(rx, 0, &right, Role::Dim);
        }
        let keys = if w >= 70 {
            " t w m calendario · c tema · e tarifa · esc inicio · q salir "
        } else {
            " t w m · c · e · esc · q "
        };
        if (keys.chars().count() as i32) < w - 4 {
            self.text(2, h - 1, keys, Role::Dim);
        }
    }

    // ── full ────────────────────────────────────────────────────────────

    fn full(&mut self, d: &PanelData, w: i32, h: i32, hits: &mut Hits) {
        let rw = ((f64::from(w - 4) * 0.34) as i32).clamp(30, 56);
        let xr = w - 2 - rw;
        let tw = (xr - 3 - 2) / 3; // three tiles, two 1-column gaps
        // The first row (the parts, with their own last minutes) grows with
        // the terminal; the second row is facts and keeps its five rows.
        let th = (h - 39).clamp(5, 16);
        let th2 = 5;
        let (y1, y2) = (2, 2 + th + 1);
        let band = d.total.map(|t| d.bands.band(t));

        self.part_tile(2, y1, tw, th, "CPU", d.cpu, d.total, d, 1);
        self.part_tile(2 + tw + 1, y1, tw, th, "GPU", d.gpu, d.total, d, 2);
        self.total_tile(2 + 2 * (tw + 1), y1, tw, th, d, band);
        self.peak_tile(2, y2, tw, th2, d);
        self.profile_tile(2 + tw + 1, y2, tw, th2, d);
        self.coverage_tile(2 + 2 * (tw + 1), y2, tw, th2, d);
        self.consumption(xr, 2, rw, th + th2 + 1, d, hits);

        let ys = y2 + th2 + 1;
        self.rule(ys, w);
        self.meter_row(ys + 1, w, d, hits);
        let yw = ys + 4;
        self.wave_header(yw, w, d, band);
        self.wave(2, yw + 1, w - 4, h - 2 - yw, d);
    }

    /// A tile's box and name; the bulb is drawn by the caller when it has one.
    fn tile(&mut self, x: i32, y: i32, w: i32, h: i32, name: &str, lit: bool) {
        let border = self.st(if lit { Role::Highlight } else { Role::Border });
        self.c.boxed(x, y, w, h, Line::Round, border);
        self.text_b(x + 2, y + 1, name, if lit { Role::Fg } else { Role::Dim });
    }

    /// The original's bulb (` . `, `(█)`, ` ▀ `) in dots: its ink is the
    /// part's level on the wave's scale.
    fn bulb(&mut self, x: i32, y: i32, level: f64, role: Role) {
        let lit = level >= 0.34;
        let ink = halftone::dot(level);
        if level >= 0.67 {
            self.text(x + 2, y, ".", Role::Highlight);
        }
        self.text(x + 1, y + 1, "(", Role::Off);
        self.text(
            x + 2,
            y + 1,
            &ink.to_string(),
            if lit { role } else { Role::Off },
        );
        self.text(x + 3, y + 1, ")", Role::Off);
        self.text(x + 2, y + 2, "▀", Role::Off);
    }

    /// `━━━━●───  59 %`: the part's share of the total.
    fn share(&mut self, x: i32, y: i32, w: i32, share: Option<f64>, role: Role) {
        let n = (w - 6).max(3);
        let Some(s) = share else {
            let off = self.st(Role::Off);
            self.c.hline(x, x + n - 1, y, '─', off);
            return;
        };
        let k = ((s * f64::from(n - 1)).round() as i32).clamp(0, n - 1);
        let on = self.st(role);
        let off = self.st(Role::Off);
        if k > 0 {
            self.c.hline(x, x + k - 1, y, '━', on);
        }
        self.c.set(x + k, y, '●', on);
        if k < n - 1 {
            self.c.hline(x + k + 1, x + n - 1, y, '─', off);
        }
        self.text(x + n + 1, y, &format!("{:>3.0} %", s * 100.0), Role::Dim);
    }

    #[allow(clippy::too_many_arguments)]
    fn part_tile(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        name: &str,
        v: Option<f64>,
        total: Option<f64>,
        d: &PanelData,
        which: usize,
    ) {
        // CUJ 1: a stale number stays on screen, dimmed; only fresh ones light.
        let stale = !matches!(d.feed, Feed::Live(a) if a < STALE_S);
        let fresh = v.filter(|_| !stale);
        let level = fresh.map_or(0.0, |v| d.bands.level(v));
        let role = fresh.map_or(Role::Off, |v| d.bands.band(v).role());
        self.tile(x, y, w, h, name, level >= 0.34);
        self.bulb(x + w - 7, y + 1, level, role);
        self.text_b(
            x + 2,
            y + 2,
            &watts(v),
            if fresh.is_some() { Role::Fg } else { Role::Dim },
        );
        let share = fresh.zip(total.filter(|t| *t > 0.0)).map(|(v, t)| v / t);
        self.share(x + 2, y + 3, w - 10, share, role);
        // Tall tiles carry the part's own last minutes.
        if h >= 7 {
            let pts: Vec<(i64, Option<f64>)> = d
                .series
                .iter()
                .map(|&(t, c, g)| (t, if which == 1 { c } else { g }))
                .collect();
            self.spark(x + 2, y + 4, w - 4, h - 5, &pts, d);
        }
    }

    /// The part's watts over `WAVE_S`, as dot columns.
    fn spark(&mut self, x: i32, y: i32, w: i32, h: i32, pts: &[(i64, Option<f64>)], d: &PanelData) {
        if w < 4 || h < 1 {
            return;
        }
        for k in 0..w {
            let at = d.now - WAVE_S * f64::from(w - 1 - k) / f64::from(w - 1);
            let Some(v) = at_time(pts, at, d.now) else {
                continue;
            };
            let role = d.bands.band(v).role();
            let st = self.st(role);
            let col = d.bands.level(v) * f64::from(h);
            for (i, ch) in halftone::column_lit(col.max(0.3)).enumerate() {
                self.c.set(x + k, y + h - 1 - i as i32, ch, st);
            }
        }
    }

    fn total_tile(&mut self, x: i32, y: i32, w: i32, h: i32, d: &PanelData, band: Option<Band>) {
        let stale = !matches!(d.feed, Feed::Live(a) if a < STALE_S);
        let band = band.filter(|_| !stale);
        let level = d.total.filter(|_| !stale).map_or(0.0, |t| d.bands.level(t));
        let role = band.map_or(Role::Off, Band::role);
        self.tile(x, y, w, h, "TOTAL", band.is_some_and(|b| b >= Band::Light));
        self.bulb(x + w - 7, y + 1, level, role);
        self.text_b(
            x + 2,
            y + 2,
            &watts(d.total),
            if band.is_some() { role } else { Role::Dim },
        );
        match (band, &d.feed) {
            (Some(b), _) => self.text(x + 2, y + 3, b.label(), role),
            (None, Feed::Live(_)) => self.text(x + 2, y + 3, "sin datos frescos", Role::Dim),
            (None, _) => self.text(x + 2, y + 3, "sin datos", Role::Dim),
        }
        if h >= 7 {
            let pts: Vec<(i64, Option<f64>)> = d
                .series
                .iter()
                .map(|&(t, c, g)| (t, c.zip(g).map(|(c, g)| c + g)))
                .collect();
            self.spark(x + 2, y + 4, w - 4, h - 5, &pts, d);
        }
    }

    fn peak_tile(&mut self, x: i32, y: i32, w: i32, h: i32, d: &PanelData) {
        self.tile(x, y, w, h, "PICO HOY", false);
        match &d.peak {
            Some((p, at)) => {
                let role = d.bands.band(*p).role();
                self.text_b(x + 2, y + 2, &watts(Some(*p)), role);
                self.text(x + 2, y + 3, &format!("a las {at}"), Role::Dim);
            }
            None => self.text(x + 2, y + 2, "—", Role::Dim),
        }
    }

    fn profile_tile(&mut self, x: i32, y: i32, w: i32, h: i32, d: &PanelData) {
        self.tile(x, y, w, h, "PERFIL", false);
        let (text, role) = match d.profile.as_deref() {
            Some(p @ "power-saver") => (p, Role::Ok),
            Some(p @ "balanced") => (p, Role::Info),
            Some(p @ "performance") => (p, Role::Warn),
            Some(p) => (p, Role::Fg),
            None => ("—", Role::Dim),
        };
        self.text_b(x + 2, y + 2, text, role);
        self.text(x + 2, y + 3, "de energía", Role::Dim);
    }

    fn coverage_tile(&mut self, x: i32, y: i32, w: i32, h: i32, d: &PanelData) {
        self.tile(x, y, w, h, "COBERTURA", false);
        match d.coverage {
            Some(c) => {
                let role = if c >= 0.95 {
                    Role::Ok
                } else if c >= 0.5 {
                    Role::Warn
                } else {
                    Role::Critical
                };
                self.text_b(x + 2, y + 2, &format!("{:.0} %", c * 100.0), role);
                self.text(x + 2, y + 3, "del día medido", Role::Dim);
            }
            None => self.text(x + 2, y + 2, "—", Role::Dim),
        }
    }

    /// The thermostat's place: today, week and month so far, and an arc of
    /// today against your average day (`▲` = the average).
    fn consumption(&mut self, x: i32, y: i32, w: i32, h: i32, d: &PanelData, hits: &mut Hits) {
        let border = self.st(Role::Border);
        self.c.boxed(x, y, w, h, Line::Round, border);
        self.text(x + 2, y, " Consumo ", Role::Fg);
        let rows = [
            ("Hoy", d.totals.today, &d.money[0], Range::Today),
            ("Semana", d.totals.week, &d.money[1], Range::Week),
            ("Mes", d.totals.month, &d.money[2], Range::Month),
        ];
        let top = y + if h >= 13 { 2 } else { 1 };
        for (i, (label, k, money, range)) in rows.into_iter().enumerate() {
            let yy = top + i as i32;
            self.text(x + 2, yy, label, Role::Dim);
            self.text_b(
                x + 10,
                yy,
                &kwh(k),
                if k.is_some() { Role::Fg } else { Role::Dim },
            );
            if let (Some(m), Some(_)) = (money, k) {
                let mx = x + w - 2 - m.chars().count() as i32;
                self.text(mx, yy, m, Role::Highlight);
            }
            self.hit(hits, x + 1, yy, w - 2, Hit::Open(range));
        }

        // The arc group sits on the box's floor, as the thermostat's does.
        let rate_y = y + h - 2;
        let verdict_y = rate_y - 1;
        let mark_y = verdict_y - 1;
        let arc_y = mark_y - 1;
        let title_y = arc_y - 1;
        if title_y <= top + 2 {
            return; // no room: the totals are the point
        }
        // Between the totals and the arc, when there is room: the last days.
        let free = title_y - (top + 4);
        if free >= 9 {
            self.last_days(x + 2, top + 4 + (free - 8) / 2, w - 4, d);
        }
        // The longest title that fits, never a clipped number.
        let base = "Hoy vs tu promedio".to_string();
        let title = match d.totals.avg_day {
            Some(a) => [
                format!("{base} · {} ({} días)", kwh(Some(a)), d.totals.avg_days),
                format!("{base} · {}", kwh(Some(a))),
                base,
            ]
            .into_iter()
            .find(|t| t.chars().count() as i32 <= w - 4)
            .unwrap_or_default(),
            None => base,
        };
        self.text(x + 2, title_y, &title, Role::Dim);
        let aw = w - 6;
        let ax = x + 3;
        match (d.totals.today, d.totals.avg_day) {
            (Some(t), Some(avg)) if avg > 0.0 => {
                let frac = (t / (2.0 * avg)).clamp(0.0, 1.0);
                let over = t > avg;
                let role = if over { Role::Warn } else { Role::Ok };
                let filled = (frac * f64::from(aw)).round() as i32;
                for k in 0..aw {
                    let (ch, r) = if k < filled {
                        ('●', role)
                    } else {
                        ('·', Role::Off)
                    };
                    let st = self.st(r);
                    self.c.set(ax + k, arc_y, ch, st);
                }
                self.text(ax, mark_y, "0", Role::Dim);
                self.text(ax + aw / 2, mark_y, "▲", Role::Fg);
                self.text(ax + aw - 2, mark_y, "2×", Role::Dim);
                let verdict = if over {
                    "por encima de tu promedio"
                } else {
                    "por debajo de tu promedio"
                };
                self.text(x + 2, verdict_y, verdict, role);
            }
            (_, None) => {
                let off = self.st(Role::Off);
                self.c.hline(ax, ax + aw - 1, arc_y, '·', off);
                self.text(x + 2, verdict_y, "aún no hay días previos", Role::Dim);
            }
            _ => {
                let off = self.st(Role::Off);
                self.c.hline(ax, ax + aw - 1, arc_y, '·', off);
                self.text(x + 2, verdict_y, "hoy aún sin datos", Role::Dim);
            }
        }
        self.hit(hits, x + 1, rate_y, w - 2, Hit::Price);
        match &d.rate {
            Some(r) => {
                let s = if d.two_rates {
                    format!("{r}  (p)")
                } else {
                    r.clone()
                };
                self.text(x + 2, rate_y, &s, Role::Dim);
            }
            None => self.text(x + 2, rate_y, "sin tarifa: solo kWh  (e)", Role::Dim),
        }
    }

    /// `lun 30  ●●●●●····  0.52 kWh` for the last seven days, the bar against
    /// the biggest of them.
    fn last_days(&mut self, x: i32, y: i32, w: i32, d: &PanelData) {
        const DAYS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
        use chrono::Datelike;
        self.text(x, y, "Últimos 7 días", Role::Dim);
        let max = d.totals.days.iter().filter_map(|x| x.1).fold(0.0, f64::max);
        let bw = (w - 8 - 10).max(4);
        for (i, (date, k)) in d.totals.days.iter().enumerate() {
            let yy = y + 1 + i as i32;
            let today = i == 6;
            let label = format!(
                "{} {:>2}",
                DAYS[date.weekday().num_days_from_monday() as usize],
                date.day()
            );
            self.text(x, yy, &label, if today { Role::Fg } else { Role::Dim });
            let n = match k {
                Some(k) if max > 0.0 => ((k / max) * f64::from(bw)).round() as i32,
                _ => 0,
            };
            let on = self.st(if today { Role::Accent } else { Role::Info });
            let off = self.st(Role::Off);
            for j in 0..bw {
                let (ch, st) = if j < n { ('●', on) } else { ('·', off) };
                self.c.set(x + 7 + j, yy, ch, st);
            }
            self.text(
                x + 8 + bw,
                yy,
                &kwh(*k),
                if k.is_some() { Role::Fg } else { Role::Dim },
            );
        }
    }

    /// The device row: the meter, the rate, the month's pace, the average day.
    fn meter_row(&mut self, y: i32, w: i32, d: &PanelData, hits: &mut Hits) {
        let cw = (w - 4) / 4;
        let (meter, mrole) = meter_text(&d.feed);
        let rate = d.rate.clone().unwrap_or_else(|| "sin tarifa".into());
        let proj = match (d.totals.projection, &d.money[3]) {
            (Some(k), Some(m)) => format!("{} · {m}", kwh(Some(k))),
            (Some(k), None) => kwh(Some(k)),
            _ => "—".into(),
        };
        let avg = match d.totals.avg_day {
            Some(a) => format!("{} · {} días", kwh(Some(a)), d.totals.avg_days),
            None => "—".into(),
        };
        let cells = [
            ("Medidor", meter, mrole),
            ("Tarifa", rate, Role::Fg),
            ("Proyección del mes", proj, Role::Fg),
            ("Promedio diario", avg, Role::Fg),
        ];
        for (i, (label, value, role)) in cells.into_iter().enumerate() {
            let x = 2 + i as i32 * cw;
            let room = (cw - 1).max(1) as usize;
            let mut fit: String = value.chars().take(room).collect();
            if label == "Tarifa" {
                // which of the two it is goes before half a word
                if value.chars().count() > room
                    && let Some((rate, _)) = value.rsplit_once(' ')
                {
                    fit = rate.chars().take(room).collect();
                }
                self.hit(hits, x, y, cw - 1, Hit::Price);
                self.hit(hits, x, y + 1, cw - 1, Hit::Price);
            }
            self.text(x, y, label, Role::Dim);
            self.text(x, y + 1, &fit, role);
        }
    }

    /// A full-width rule joined to the outer box.
    fn rule(&mut self, y: i32, w: i32) {
        let border = self.st(Role::Border);
        self.c.hline(1, w - 2, y, '─', border);
        self.c.set(0, y, '├', border);
        self.c.set(w - 1, y, '┤', border);
    }

    fn wave_header(&mut self, y: i32, w: i32, d: &PanelData, band: Option<Band>) {
        self.rule(y, w);
        self.text(2, y, " Potencia ahora ", Role::Dim);
        let live = matches!(d.feed, Feed::Live(a) if a < STALE_S);
        let (now, role) = match (band, live) {
            (Some(b), true) => (format!(" {} · {} ", watts(d.total), b.label()), b.role()),
            _ => (" — ".to_string(), Role::Dim),
        };
        self.text_b(18, y, &now, role);
        let span = format!(" últimos {:.0} min ", WAVE_S / 60.0);
        let sx = w - 2 - span.chars().count() as i32;
        if sx > 18 + now.chars().count() as i32 {
            self.text(sx, y, &span, Role::Dim);
        }
    }

    /// The wave: each column is the total watts at its moment (newest at the
    /// right), on the bands' log scale, plus the ripple of the current band.
    /// A column without data is a dim dot on the floor, never a zero.
    fn wave(&mut self, x: i32, y: i32, w: i32, h: i32, d: &PanelData) {
        if w < 4 || h < 1 {
            return;
        }
        match &d.feed {
            Feed::NoSource(m) => {
                let s: String = m.chars().take(w as usize).collect();
                let cx = x + (w - s.chars().count() as i32) / 2;
                self.text(cx, y + h / 2, &s, Role::Critical);
                return;
            }
            Feed::Collecting => {
                let s = "esperando la primera muestra…";
                let cx = x + (w - s.chars().count() as i32) / 2;
                self.text(cx, y + h / 2, s, Role::Dim);
                return;
            }
            Feed::Live(_) => {}
        }
        let pts: Vec<(i64, Option<f64>)> = d
            .series
            .iter()
            .map(|&(t, c, g)| (t, c.zip(g).map(|(c, g)| c + g)))
            .collect();
        let now_band = d
            .total
            .filter(|_| matches!(d.feed, Feed::Live(a) if a < STALE_S))
            .map(|t| d.bands.band(t));
        let rip = now_band.map_or((0.0, 0.0), Band::ripple);
        let off = self.st(Role::Off);
        for k in 0..w {
            let at = d.now - WAVE_S * f64::from(w - 1 - k) / f64::from(w - 1);
            let Some(v) = at_time(&pts, at, d.now) else {
                self.c.set(x + k, y + h - 1, '·', off);
                continue;
            };
            let lift = d.bands.level(v) + ripple(f64::from(k), d.t, rip);
            let col = (lift * f64::from(h)).clamp(0.35, f64::from(h));
            let st = self.st(d.bands.band(v).role());
            for (i, ch) in halftone::column_lit(col).enumerate() {
                self.c.set(x + k, y + h - 1 - i as i32, ch, st);
            }
        }
    }

    // ── compact and minimal ────────────────────────────────────────────

    fn compact(&mut self, d: &PanelData, w: i32, h: i32, hits: &mut Hits) {
        let tw = (w - 4 - 2) / 3;
        let parts = [("CPU", d.cpu), ("GPU", d.gpu), ("TOTAL", d.total)];
        let live = matches!(d.feed, Feed::Live(a) if a < STALE_S);
        for (i, (name, v)) in parts.into_iter().enumerate() {
            let x = 2 + i as i32 * (tw + 1);
            let role = v
                .filter(|_| live)
                .map_or(Role::Dim, |v| d.bands.band(v).role());
            let border = self.st(Role::Border);
            self.c.boxed(x, 1, tw, 4, Line::Round, border);
            self.text_b(x + 2, 2, name, Role::Dim);
            let val = watts(v);
            self.text_b(x + tw - 2 - val.chars().count() as i32, 2, &val, role);
            let v = v.filter(|_| live);
            if i < 2 {
                let share = v.zip(d.total.filter(|t| *t > 0.0)).map(|(v, t)| v / t);
                self.share(x + 2, 3, tw - 4, share, role);
            } else if let Some(b) = v.map(|v| d.bands.band(v)) {
                self.text(x + 2, 3, b.label(), b.role());
            }
        }
        self.totals_lines(2, 6, w / 2 - 2, d, hits);
        let (meter, mrole) = meter_text(&d.feed);
        let rx = w / 2 + 1;
        self.text(rx, 6, "Medidor ", Role::Dim);
        self.text(rx + 8, 6, &meter, mrole);
        if let Some((p, at)) = &d.peak {
            self.text(rx, 7, "Pico    ", Role::Dim);
            self.text(
                rx + 8,
                7,
                &format!("{} a las {at}", watts(Some(*p))),
                Role::Fg,
            );
        }
        if let Some(p) = &d.profile {
            self.text(rx, 8, "Perfil  ", Role::Dim);
            self.text(rx + 8, 8, p, Role::Fg);
        }
        let band = d.total.filter(|_| live).map(|t| d.bands.band(t));
        self.wave_header(9, w, d, band);
        self.wave(2, 10, w - 4, h - 11, d);
    }

    /// `Hoy  1.23 kWh  $1.181` ×3, clickable.
    fn totals_lines(&mut self, x: i32, y: i32, w: i32, d: &PanelData, hits: &mut Hits) {
        let rows = [
            ("Hoy", d.totals.today, &d.money[0], Range::Today),
            ("Semana", d.totals.week, &d.money[1], Range::Week),
            ("Mes", d.totals.month, &d.money[2], Range::Month),
        ];
        for (i, (label, k, money, range)) in rows.into_iter().enumerate() {
            let yy = y + i as i32;
            self.text(x, yy, label, Role::Dim);
            self.text_b(
                x + 8,
                yy,
                &kwh(k),
                if k.is_some() { Role::Fg } else { Role::Dim },
            );
            if let (Some(m), Some(_)) = (money, k) {
                self.text(x + 19, yy, m, Role::Highlight);
            }
            self.hit(hits, x, yy, w, Hit::Open(range));
        }
    }

    fn minimal(&mut self, d: &PanelData, w: i32, h: i32, hits: &mut Hits) {
        let live = matches!(d.feed, Feed::Live(a) if a < STALE_S);
        let role = d
            .total
            .filter(|_| live)
            .map_or(Role::Dim, |t| d.bands.band(t).role());
        let val = if live { Role::Fg } else { Role::Dim };
        self.text(2, 1, "CPU", Role::Dim);
        self.text_b(6, 1, &watts(d.cpu), val);
        self.text(15, 1, "GPU", Role::Dim);
        self.text_b(19, 1, &watts(d.gpu), val);
        self.text_b(28, 1, &watts(d.total), role);
        self.text(2, 2, "Hoy", Role::Dim);
        self.text_b(6, 2, &kwh(d.totals.today), Role::Fg);
        if let (Some(m), Some(_)) = (&d.money[0], d.totals.today) {
            self.text(17, 2, m, Role::Highlight);
        }
        self.hit(hits, 2, 2, w - 4, Hit::Open(Range::Today));
        let (meter, mrole) = meter_text(&d.feed);
        self.text(2, 3, &meter, mrole);
        self.wave(2, 4, w - 4, h - 5, d);
    }
}

/// `● hace 3 s`, coloured by how fresh it is.
fn meter_text(feed: &Feed) -> (String, Role) {
    match feed {
        Feed::NoSource(_) => ("● sin fuente".into(), Role::Critical),
        Feed::Collecting => ("● esperando datos".into(), Role::Info),
        Feed::Live(a) if *a < AGE_WARN_S => (format!("● hace {a} s"), Role::Ok),
        Feed::Live(a) if *a < STALE_S => (format!("● hace {a} s"), Role::Warn),
        Feed::Live(a) if *a < 120 => (format!("● sin datos hace {a} s"), Role::Critical),
        Feed::Live(a) => (format!("● sin datos hace {} min", a / 60), Role::Critical),
    }
}

/// A channel at time `at`, between two samples no more than `MAX_DT` apart;
/// after the newest sample it holds for `MAX_DT`. `None` inside a gap.
fn at_time(pts: &[(i64, Option<f64>)], at: f64, now: f64) -> Option<f64> {
    let i = pts.partition_point(|p| (p.0 as f64) < at);
    match (i.checked_sub(1).and_then(|j| pts.get(j)), pts.get(i)) {
        (Some(a), Some(b)) => {
            let span = (b.0 - a.0) as f64;
            if span > MAX_DT {
                return None;
            }
            let (va, vb) = (a.1?, b.1?);
            let k = if span > 0.0 {
                (at - a.0 as f64) / span
            } else {
                0.0
            };
            Some(va + (vb - va) * k)
        }
        (None, Some(b)) if (b.0 as f64 - at).abs() < 1e-9 => b.1,
        (Some(a), None) if at - a.0 as f64 <= MAX_DT && at <= now + 1.0 => a.1,
        _ => None,
    }
}
