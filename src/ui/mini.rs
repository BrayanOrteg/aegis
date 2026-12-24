//! The mini window's views, drawn on its pixels and not on cells: their
//! figures, small letters and margins do not fit in a grid of 30×4.
//!
//! A view is a `Sketch`, a list of what there is and where. The app leaves the
//! one of each frame here (`show`), and the window paints it when it changes.
//! Lengths are pixels at 100 %, from the window's corner.

use crate::theme::color::mix;
use crate::theme::{Role, Roles};
use ratatui::style::Color;
use std::cell::RefCell;
use std::rc::Rc;

/// The window, and the margin that views keep.
pub const SIZE: (f32, f32) = (290.0, 100.0);
pub const PAD: f32 = 10.0;
/// The width between the margins.
pub const WIDE: f32 = SIZE.0 - 2.0 * PAD;
/// A letter's advance at size 1, 15 px.
pub const ADVANCE: f32 = 9.0;
/// The sizes: of the figure of each view, and of what is secondary.
pub const BIG: f32 = 2.0;
pub const SMALL: f32 = 0.84;
/// What a `Line` keeps under its zero.
pub const GROUND: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// `foot` is the line the letters stand on.
    Text {
        x: f32,
        foot: f32,
        size: f32,
        bold: bool,
        ink: Color,
        text: String,
    },
    /// With round corners.
    Block {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        round: f32,
        ink: Color,
    },
    Dot {
        x: f32,
        y: f32,
        r: f32,
        ink: Color,
    },
    /// Heights 0–1 from side to side, oldest first, over ground that fades to
    /// the foot. `None` is a gap.
    Line {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        points: Vec<Option<f32>>,
        ink: Color,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sketch {
    roles: Roles,
    /// Nothing in it is current: it is all dim.
    stale: bool,
    pub items: Vec<Item>,
}

/// How a text looks.
#[derive(Clone, Copy, Debug)]
pub struct Type {
    pub ink: Color,
    pub size: f32,
    pub bold: bool,
}

impl Type {
    pub fn bold(self) -> Type {
        Type { bold: true, ..self }
    }

    pub fn sized(self, size: f32) -> Type {
        Type { size, ..self }
    }
}

/// How wide `text` is at `size`.
pub fn width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * ADVANCE * size
}

impl Sketch {
    pub fn new(roles: Roles, stale: bool) -> Sketch {
        Sketch {
            roles,
            stale,
            items: Vec::new(),
        }
    }

    /// A text's colour, dim when nothing is current.
    pub fn ink(&self, role: Role) -> Type {
        let role = if self.stale { Role::Dim } else { role };
        Type {
            ink: self.roles.get(role),
            size: 1.0,
            bold: false,
        }
    }

    /// Between a label and a figure: a value that is not the main one.
    pub fn soft(&self) -> Type {
        let dim = self.ink(Role::Dim);
        Type {
            ink: mix(dim.ink, self.ink(Role::Fg).ink, 0.55),
            ..dim
        }
    }

    /// `role` over the ground, `k` of it.
    pub fn shade(&self, role: Role, k: f64) -> Color {
        mix(self.roles.layer(0), self.ink(role).ink, k)
    }

    /// From `x` after the margin; returns where it ends.
    pub fn text(&mut self, x: f32, foot: f32, text: &str, t: Type) -> f32 {
        self.items.push(Item::Text {
            x: PAD + x,
            foot: PAD + foot,
            size: t.size,
            bold: t.bold,
            ink: t.ink,
            text: text.into(),
        });
        x + width(text, t.size)
    }

    /// The same, but it ends at `x`; returns where it begins.
    pub fn text_to(&mut self, x: f32, foot: f32, text: &str, t: Type) -> f32 {
        let from = x - width(text, t.size);
        self.text(from, foot, text, t);
        from
    }

    pub fn block(&mut self, (x, y, w, h): (f32, f32, f32, f32), round: f32, ink: Color) {
        let (x, y) = (PAD + x, PAD + y);
        self.items.push(Item::Block {
            x,
            y,
            w,
            h,
            round,
            ink,
        });
    }

    pub fn dot(&mut self, x: f32, y: f32, r: f32, ink: Color) {
        let (x, y) = (PAD + x, PAD + y);
        self.items.push(Item::Dot { x, y, r, ink });
    }

    /// Faint dots, `w` long.
    pub fn dotted(&mut self, x: f32, y: f32, w: f32) {
        let off = self.roles.get(Role::Off);
        for i in 0..=(w / 4.0) as i32 {
            self.dot(x + i as f32 * 4.0, y, 0.55, off);
        }
    }

    /// A thin line that says how much `share`, 0–1, is, on its dotted whole.
    pub fn meter(&mut self, x: f32, y: f32, w: f32, share: Option<f64>, role: Role) {
        self.dotted(x, y, w);
        if let Some(share) = share {
            let (long, ink) = (w * share.clamp(0.0, 1.0) as f32, self.ink(role).ink);
            self.block((x, y - 0.9, long.max(1.8), 1.8), 0.9, ink);
            self.dot(x + long, y, 2.1, ink);
        }
    }

    /// The last minutes, between the margins: at the window's edge a low line
    /// is lost, and its round corners cut it.
    pub fn line(&mut self, y: f32, points: Vec<Option<f32>>, role: Role) {
        let h = SIZE.1 - 2.0 * PAD + 1.0 - y;
        self.dotted(0.0, y, WIDE);
        self.dotted(0.0, y + (h - GROUND) / 2.0, WIDE);
        self.items.push(Item::Line {
            x: PAD,
            y: PAD + y,
            w: WIDE,
            h,
            points,
            ink: self.ink(role).ink,
        });
    }

    /// What it says, a line for each row of text, from left to right.
    pub fn says(&self) -> String {
        let mut texts: Vec<(f32, f32, &str)> = self
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text { x, foot, text, .. } => Some((*foot, *x, text.as_str())),
                _ => None,
            })
            .collect();
        texts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut out = String::new();
        let mut last = None;
        for (foot, _, text) in texts {
            out += match last {
                None => "",
                Some(f) if f == foot => " ",
                Some(_) => "\n",
            };
            out += text;
            last = Some(foot);
        }
        out
    }

    /// The first text that leaves the window or runs into another one.
    pub fn clash(&self) -> Option<String> {
        // the room of its capitals and digits
        let boxes: Vec<_> = self
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text {
                    x,
                    foot,
                    size,
                    text,
                    ..
                } => {
                    let top = foot - 11.0 * size;
                    Some((*x, top, x + width(text, *size), *foot, text))
                }
                _ => None,
            })
            .collect();
        let edge = PAD - 6.0;
        for (i, a) in boxes.iter().enumerate() {
            let inside = a.0 >= edge
                && a.1 >= 3.0
                && a.2 <= SIZE.0 - edge + 0.01
                && a.3 <= SIZE.1 - edge + 0.01;
            if !inside {
                return Some(format!("{:?} leaves the window", a.4));
            }
            let hit = boxes[..i]
                .iter()
                .find(|b| a.0 < b.2 - 0.01 && b.0 < a.2 - 0.01 && a.1 < b.3 && b.1 < a.3);
            if let Some(b) = hit {
                return Some(format!("{:?} on {:?}", a.4, b.4));
            }
        }
        None
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Sketch>>> = const { RefCell::new(None) };
}

/// Leaves this frame's view for the window; `None` outside the mini mode.
pub fn show(sketch: Option<Sketch>) {
    CURRENT.set(sketch.map(Rc::new));
}

pub fn current() -> Option<Rc<Sketch>> {
    CURRENT.with_borrow(Clone::clone)
}
