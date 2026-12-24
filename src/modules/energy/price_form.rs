//! The form for the price of a kWh (`e` on Energy): the currency, the rate and,
//! for a bill with two, the other one. It takes every key and click while it is
//! open, and only says what was chosen: `app` writes the file.

use crate::tariff::{CURRENCIES, Currency, Tariff};
use crate::theme::color::mix;
use crate::theme::{Role, Roles};
use crate::ui::kit::{Canvas, fit};
use crate::ui::panel;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::RefCell;

const WIDTH: u16 = 54;
const HEIGHT: u16 = 12;
/// Longer than any price.
const TYPED: usize = 12;
/// What the example is of: a day of a PC.
const EXAMPLE: f64 = 1.85;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Currency,
    Main,
    Second,
    Save,
    Cancel,
}

const PARTS: [Part; 5] = [
    Part::Currency,
    Part::Main,
    Part::Second,
    Part::Save,
    Part::Cancel,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    On(Part),
    Turn(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Open,
    Cancel,
    Save,
}

#[derive(Debug)]
pub struct PriceForm {
    at: Part,
    currency: usize,
    /// As typed: the price on screen by default, and the other one.
    texts: [String; 2],
    /// Nothing was typed since the field was reached: the first digit replaces
    /// what it has.
    fresh: bool,
    /// Why it was not saved.
    pub failed: Option<String>,
    /// Where the last frame drew each part.
    hits: RefCell<Vec<(Rect, Hit)>>,
}

impl PriceForm {
    pub fn new(tariff: &Tariff) -> PriceForm {
        let money = tariff.currency;
        let typed = |v: Option<f64>| v.map_or(String::new(), |v| money.typed(v));
        let (main, second) = tariff.prices();
        PriceForm {
            at: Part::Currency,
            currency: CURRENCIES.iter().position(|c| c == money).unwrap_or(0),
            texts: [typed(main), typed(second)],
            fresh: true,
            failed: None,
            hits: RefCell::default(),
        }
    }

    pub fn currency(&self) -> &'static Currency {
        &CURRENCIES[self.currency]
    }

    /// The two prices, or what is wrong with them. Without any there is no
    /// money on screen, which is an answer too.
    pub fn prices(&self) -> Result<(Option<f64>, Option<f64>), &'static str> {
        let read = |text: &str| match text {
            "" => Ok(None),
            t => match self.currency().parse(t) {
                Some(v) => Ok(Some(v)),
                None => Err("eso no es un precio"),
            },
        };
        let prices = (read(&self.texts[0])?, read(&self.texts[1])?);
        if prices.0.is_none() && prices.1.is_some() {
            return Err("falta el valor del kWh");
        }
        Ok(prices)
    }

    pub fn on_key(&mut self, code: KeyCode) -> Answer {
        self.failed = None;
        match (code, self.at) {
            (KeyCode::Esc, _) => return Answer::Cancel,
            (KeyCode::Enter, Part::Save) => return self.save(),
            (KeyCode::Enter, Part::Cancel) => return Answer::Cancel,
            (KeyCode::Down | KeyCode::Tab | KeyCode::Enter, _) => self.step(1),
            (KeyCode::Up | KeyCode::BackTab, _) => self.step(PARTS.len() - 1),
            (KeyCode::Left | KeyCode::Right, Part::Currency) => self.turn(code == KeyCode::Right),
            (KeyCode::Left | KeyCode::Right, Part::Save) => self.at = Part::Cancel,
            (KeyCode::Left | KeyCode::Right, Part::Cancel) => self.at = Part::Save,
            (_, Part::Main | Part::Second) => self.write(code),
            _ => {}
        }
        Answer::Open
    }

    pub fn on_click(&mut self, col: u16, row: u16) -> Answer {
        let at = Position::new(col, row);
        let hit = self
            .hits
            .borrow()
            .iter()
            .find(|h| h.0.contains(at))
            .copied();
        self.failed = None;
        match hit {
            Some((_, Hit::On(Part::Save))) => return self.save(),
            Some((_, Hit::On(Part::Cancel))) => return Answer::Cancel,
            Some((_, Hit::On(part))) => self.go(part),
            Some((_, Hit::Turn(next))) => {
                self.go(Part::Currency);
                self.turn(next);
            }
            // a click out of it would lose what was typed
            None => {}
        }
        Answer::Open
    }

    fn save(&mut self) -> Answer {
        match self.prices() {
            Ok(_) => Answer::Save,
            Err(why) => {
                self.failed = Some(why.into());
                Answer::Open
            }
        }
    }

    fn go(&mut self, part: Part) {
        self.at = part;
        self.fresh = true;
    }

    fn step(&mut self, n: usize) {
        let i = PARTS.iter().position(|&p| p == self.at).unwrap_or(0);
        self.go(PARTS[(i + n) % PARTS.len()]);
    }

    /// Another currency: the figures stay, written its way.
    fn turn(&mut self, next: bool) {
        let old = self.currency();
        let n = CURRENCIES.len();
        self.currency = (self.currency + if next { 1 } else { n - 1 }) % n;
        let new = self.currency();
        for text in &mut self.texts {
            if let Some(v) = old.parse(text) {
                *text = new.typed(v);
            }
        }
    }

    fn write(&mut self, code: KeyCode) {
        let text = &mut self.texts[usize::from(self.at == Part::Second)];
        match code {
            KeyCode::Char(c) if c.is_ascii_digit() || c == ',' || c == '.' => {
                if self.fresh {
                    text.clear();
                }
                if text.len() < TYPED {
                    text.push(c);
                }
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Delete => text.clear(),
            _ => return,
        }
        self.fresh = false;
    }

    /// In the middle of `area`; false when it does not fit.
    pub fn draw(&self, buf: &mut Buffer, area: Rect, roles: Roles) -> bool {
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let w = WIDTH.min(area.width.saturating_sub(2));
        if w < 38 || area.height < HEIGHT {
            return false;
        }
        let rect = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + (area.height - HEIGHT) / 2,
            width: w,
            height: HEIGHT,
        };
        let inner = roles.layer(2);
        panel::over(buf, rect, (mix(inner, roles.get(Role::Accent), 0.6), inner));
        let mut c = Canvas::new(buf, rect);
        let st = |r: Role| Style::default().fg(roles.get(r));
        let bold = |r: Role| st(r).add_modifier(Modifier::BOLD);
        let room = usize::from(w) - 6;
        let mut hit = |x: i32, y: i32, w: usize, h: Hit| {
            let r = Rect::new(rect.x + x as u16, rect.y + y as u16, w as u16, 1);
            hits.push((r, h));
        };

        c.text(3, 1, "Tu tarifa", bold(Role::Accent));
        let x = 18;
        let wide = usize::from(w) - 3 - x as usize;
        for (y, part, label) in [
            (3, Part::Currency, "Moneda"),
            (4, Part::Main, "Valor kWh"),
            (5, Part::Second, "Segundo valor"),
        ] {
            let on = self.at == part;
            c.text(
                3,
                y,
                label,
                if on {
                    bold(Role::Accent)
                } else {
                    st(Role::Dim)
                },
            );
            hit(3, y, room, Hit::On(part));
            let ink = if on { bold(Role::Fg) } else { st(Role::Fg) };
            if part == Part::Currency {
                let money = self.currency();
                let name = fit(&format!("{} · {}", money.code, money.name), wide - 4);
                let end = x + 2 + name.chars().count() as i32 + 1;
                let arrow = st(if on { Role::Accent } else { Role::Dim });
                c.text(x, y, "‹", arrow);
                c.text(x + 2, y, &name, ink);
                c.text(end, y, "›", arrow);
                // a cell wider than they look
                hit(x - 1, y, 3, Hit::Turn(false));
                hit(end - 1, y, 3, Hit::Turn(true));
                continue;
            }
            let text = &self.texts[usize::from(part == Part::Second)];
            let end = x + text.len() as i32;
            let marked = if on && self.fresh {
                ink.bg(roles.chosen())
            } else {
                ink
            };
            c.text(x, y, text, marked);
            if on {
                c.text(end, y, "▏", st(Role::Accent));
            }
            if part == Part::Second && text.is_empty() {
                c.text(end + 2, y, "opcional", st(Role::Off));
            }
        }

        let (hint, role) = match &self.failed {
            Some(why) => (why.as_str(), Role::Warn),
            None => (self.hint(), Role::Dim),
        };
        c.text(3, 7, &fit(hint, room), st(role));
        let money = self.currency();
        let (example, role) = match self.prices() {
            Ok((Some(v), _)) => {
                let cost = money.amount(v * EXAMPLE);
                (format!("{EXAMPLE} kWh = {cost}"), Role::Highlight)
            }
            Ok(_) => ("sin valor: solo kWh, sin dinero".into(), Role::Dim),
            Err(_) => ("—".into(), Role::Dim),
        };
        c.text(3, 8, "Se verá así", st(Role::Dim));
        c.text(x, 8, &fit(&example, wide), st(role));

        let mut x = i32::from(w) - 3 - 11 - 1 - 12;
        for (part, label) in [(Part::Save, "Guardar"), (Part::Cancel, "Cancelar")] {
            let n = label.len() + 4;
            if self.at == part {
                let style = bold(Role::Accent).bg(roles.chosen());
                c.text(x, 10, &format!("› {label} ‹"), style);
            } else {
                c.text(x + 2, 10, label, st(Role::Dim));
            }
            hit(x, 10, n, Hit::On(part));
            x += n as i32 + 1;
        }
        // the arrows are over their row
        hits.sort_by_key(|h| matches!(h.1, Hit::On(_)));
        true
    }

    fn hint(&self) -> &'static str {
        match self.at {
            Part::Currency => "←→ cambia la moneda, no convierte el valor",
            Part::Main => "lo que cuesta cada kWh en tu recibo",
            Part::Second => "si tu recibo tiene otro, como el subsidiado",
            Part::Save | Part::Cancel => "↑↓ elegir · ⏎ aceptar · esc cancelar",
        }
    }
}
