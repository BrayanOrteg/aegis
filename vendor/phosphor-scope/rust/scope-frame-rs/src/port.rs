//! The Rust port of `scope-frame.mjs`: one frame of `pieces/phosphor-scope-xy.js`
//! (with the parts of `lib/kit.js` it uses: `Grid`, `palette`, `TAU`).
//!
//! Original: ascii-magic-art, "Round Tube XY Scope" (phosphor-scope-xy),
//! Copyright (c) 2026 ASCII Magic (ascii-magic.com), MIT License.

#![forbid(unsafe_code)]

use crate::js::{math_round, number_to_string};
use std::f64::consts::{PI, TAU};

const W: usize = 100;
const H: usize = 34;
const BIT: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
const RATIOS: [[f64; 2]; 5] = [[1., 2.], [2., 3.], [3., 4.], [1., 3.], [3., 5.]];
const SEG: f64 = 7.0;
const PERIOD: f64 = SEG * 5.0;
const CX: f64 = 34.0;
const CY: f64 = 16.5;
const RX: f64 = 29.0;
const RY: f64 = 14.5;
const NOT_ITERABLE: &str =
    "TypeError: undefined is not iterable (cannot read property Symbol(Symbol.iterator))";

/// `kit.js` `Grid`, only what the piece uses. Coordinates are already integers here.
struct Grid {
    ch: Vec<char>,
    co: Vec<char>,
}

impl Grid {
    fn new() -> Self {
        Self {
            ch: vec![' '; W * H],
            co: vec![' '; W * H],
        }
    }
    fn set(&mut self, x: i64, y: i64, ch: char, co: Option<char>) {
        if x < 0 || y < 0 || x >= W as i64 || y >= H as i64 {
            return;
        }
        let i = x as usize + y as usize * W;
        self.ch[i] = ch;
        if let Some(c) = co {
            self.co[i] = c;
        }
    }
    fn get(&self, x: i64, y: i64) -> char {
        if x < 0 || y < 0 || x >= W as i64 || y >= H as i64 {
            ' '
        } else {
            self.ch[x as usize + y as usize * W]
        }
    }
    fn text(&mut self, x: i64, y: i64, s: &str, co: char) {
        for (i, c) in s.chars().enumerate() {
            self.set(x + i as i64, y, c, Some(co));
        }
    }
    fn heavy_box(&mut self, x: i64, y: i64, w: i64, h: i64, co: char) {
        for i in x + 1..=x + w - 2 {
            self.set(i, y, '━', Some(co));
            self.set(i, y + h - 1, '━', Some(co));
        }
        for j in y + 1..=y + h - 2 {
            self.set(x, j, '┃', Some(co));
            self.set(x + w - 1, j, '┃', Some(co));
        }
        self.set(x, y, '┏', Some(co));
        self.set(x + w - 1, y, '┓', Some(co));
        self.set(x, y + h - 1, '┗', Some(co));
        self.set(x + w - 1, y + h - 1, '┛', Some(co));
    }
}

fn in_face(x: f64, y: f64) -> bool {
    ((x - CX + 0.5) / RX).hypot((y - CY + 0.5) / RY) < 1.0
}

/// The original's frame at time `t`, as its `{ text, color }`.
fn render(t: f64) -> Result<(String, String), String> {
    let mut g = Grid::new();
    let mut bits = vec![0u8; W * H];
    let mut lev = vec![0u8; W * H];
    let lt = t % PERIOD;
    let si = (lt / SEG).floor();
    let k = (lt % SEG) / SEG;
    for y in 0..H as i64 {
        for x in 0..W as i64 {
            g.set(
                x,
                y,
                if (x * 7 + y * 3) % 23 == 0 {
                    '▓'
                } else {
                    '█'
                },
                Some('8'),
            );
        }
    }
    for x in 0..W as i64 {
        g.set(x, 0, '▀', Some('9'));
        g.set(x, H as i64 - 1, '▄', Some('7'));
    }
    for y in 0..H as i64 {
        for x in 0..68 {
            let r = ((x as f64 - CX + 0.5) / RX).hypot((y as f64 - CY + 0.5) / RY);
            if r < 1.0 {
                g.set(x, y, ' ', Some('c'));
            } else if r < 1.07 {
                g.set(x, y, '█', Some('a'));
            } else if r < 1.14 {
                g.set(x, y, '▓', Some('7'));
            }
        }
    }
    for gx in -4..=4 {
        for gy in -3..=3 {
            let x = math_round(CX + gx as f64 * 5.5);
            let y = math_round(CY + gy as f64 * 3.5);
            if ((x - CX + 0.5) / RX).hypot((y - CY + 0.5) / RY) < 0.95 {
                g.set(x as i64, y as i64, '+', Some('5'));
            }
        }
    }
    let cy = math_round(CY) as i64;
    let mut x = math_round(CX - RX * 0.9);
    while x <= CX + RX * 0.9 {
        if g.get(x as i64, cy) == ' ' {
            g.set(x as i64, cy, '·', Some('5'));
        }
        x += 1.0;
    }
    let mut y = math_round(CY - RY * 0.9);
    while y <= CY + RY * 0.9 {
        if g.get(CX as i64, y as i64) == ' ' {
            g.set(CX as i64, y as i64, '·', Some('5'));
        }
        y += 1.0;
    }
    // the beam with its afterglow
    let mut trace = |tt: f64, l: u8| -> Result<(), String> {
        let lt = ((tt % PERIOD) + PERIOD) % PERIOD;
        let si = (lt / SEG).floor();
        let k = (lt % SEG) / SEG;
        let [a, b] = ratio(si)?;
        let ph = tt * 0.9;
        let amp = if k < 0.08 {
            k / 0.08
        } else if k > 0.92 {
            (1.0 - k) / 0.08
        } else {
            1.0
        };
        for i in 0..700 {
            let s = (i as f64 / 700.0) * TAU;
            let (sx, sy) = ((a * s + ph).sin(), (b * s).sin());
            let px = math_round((CX + sx * (RX - 6.0) * amp) * 2.0);
            let py = math_round((CY + sy * (RY - 3.0) * amp) * 4.0);
            // NaN fails every comparison in JS, so it falls through to the index below.
            if px < 0.0 || py < 0.0 || px >= (W * 2) as f64 || py >= (H * 4) as f64 {
                continue;
            }
            if px.is_nan() || py.is_nan() {
                return Err(NOT_ITERABLE.into());
            }
            let (px, py) = (px as usize, py as usize);
            let idx = (px >> 1) + (py >> 2) * W;
            bits[idx] |= BIT[py & 3][px & 1];
            if l > lev[idx] {
                lev[idx] = l;
            }
        }
        Ok(())
    };
    trace(t - 0.24, 1)?;
    trace(t - 0.16, 2)?;
    trace(t - 0.08, 3)?;
    trace(t, 4)?;
    for i in 0..W * H {
        if bits[i] != 0 && in_face((i % W) as f64, (i / W) as f64) {
            g.ch[i] = char::from_u32(0x2800 + u32::from(bits[i])).unwrap_or(' ');
            g.co[i] = ['0', '1', '2', '3', '4'][usize::from(lev[i]) - 1];
        }
    }
    // control panel
    const PX: i64 = 70;
    for j in 0..30 {
        for i in 0..28 {
            g.set(PX + i, 2 + j, ' ', None);
        }
    }
    g.heavy_box(PX, 2, 28, 30, '7');
    g.text(PX + 2, 2, " X-Y MODE ", 'f');
    let [a, b] = ratio(si)?;
    let turning = k > 0.9 || k < 0.1;
    let k_ang = si * 3.0 + if turning { (t * 8.0).floor() } else { 0.0 };
    let mut knob = |x: i64, y: i64, label: &str, ang: f64| -> Result<(), String> {
        let i = ((math_round(ang) % 4.0) + 4.0) % 4.0;
        if !i.is_finite() {
            return Err("TypeError: Cannot read properties of undefined (reading 'length')".into());
        }
        g.text(x, y, ["(|)", "(/)", "(-)", "(\\)"][i as usize], '9');
        g.text(x - 1, y + 1, label, '8');
        Ok(())
    };
    knob(PX + 4, 4, "CH1 FREQ", k_ang)?;
    knob(PX + 17, 4, "CH2 FREQ", k_ang + 1.0)?;
    knob(PX + 4, 8, "VOLTS", 1.0)?;
    knob(PX + 17, 8, "VOLTS", 1.0)?;
    knob(PX + 4, 12, "INTENS", 2.0)?;
    knob(PX + 17, 12, "FOCUS", 3.0)?;
    let pad =
        |s: String, n: usize| format!("{}{s}", " ".repeat(n.saturating_sub(s.chars().count())));
    g.text(
        PX + 3,
        16,
        &format!("CH1 {} Hz", pad(number_to_string(220.0 * a), 4)),
        'f',
    );
    g.text(
        PX + 3,
        17,
        &format!("CH2 {} Hz", pad(number_to_string(220.0 * b), 4)),
        'f',
    );
    g.text(
        PX + 3,
        18,
        &format!("RATIO {}:{}", number_to_string(a), number_to_string(b)),
        if turning { '2' } else { '3' },
    );
    let phase = math_round(((t * 0.9 * 180.0) / PI) % 360.0);
    g.text(
        PX + 3,
        19,
        &format!("PHASE {}°", pad(number_to_string(phase), 3)),
        '9',
    );
    g.text(PX + 3, 22, "CH1", '8');
    g.text(PX + 9, 22, "CH2", '8');
    g.text(PX + 15, 22, "EXT", '8');
    g.text(PX + 3, 23, "(●)", '9');
    g.text(PX + 9, 23, "(●)", '9');
    g.text(PX + 15, 23, "(●)", '7');
    g.text(PX + 3, 26, "POWER", '8');
    g.text(PX + 10, 26, "●", 'd');
    g.text(PX + 3, 28, "▐████▌ ▐████▌", '7');
    g.text(PX + 3, 29, " X-Y    DUAL", '9');
    let rows = |v: &[char]| {
        v.chunks(W)
            .map(|r| r.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok((rows(&g.ch), rows(&g.co)))
}

/// `RATIOS[si]`, destructured: an index outside the table throws in the original.
fn ratio(si: f64) -> Result<[f64; 2], String> {
    if si.is_finite() && si >= 0.0 && si < RATIOS.len() as f64 && si == si.trunc() {
        Ok(RATIOS[si as usize])
    } else {
        Err(NOT_ITERABLE.into())
    }
}

/// JS `ToNumber`, which every use of `t` in the piece applies (`t % PERIOD`,
/// `t - 0.24`, `t * 8`): `null` and `[]` are 0, `true` is 1, a string is parsed,
/// `[x]` is `x` as a string, anything else is NaN.
fn to_number(v: &serde_json::Value) -> f64 {
    use serde_json::Value as V;
    if let Some(n) = crate::js::as_number(v) {
        return n;
    }
    match v {
        V::Null => 0.0,
        V::Bool(b) => f64::from(u8::from(*b)),
        V::String(s) => string_to_number(s),
        V::Array(a) if a.is_empty() => 0.0,
        V::Array(a) if a.len() == 1 => match &a[0] {
            V::Bool(_) | V::Object(_) => f64::NAN,
            x => to_number(x),
        },
        _ => f64::NAN,
    }
}

/// JS `StringToNumber` for decimal text: trimmed, empty is 0, `Infinity` spelled out.
fn string_to_number(s: &str) -> f64 {
    let s = s.trim();
    match s {
        "" => 0.0,
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if s
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)) =>
        {
            s.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

/// Port of `frame` (`scope-frame.mjs:7`).
pub fn frame(t: serde_json::Value) -> Result<serde_json::Value, String> {
    let (text, color) = render(to_number(&t))?;
    Ok(serde_json::json!({ "text": text, "color": color }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_100_by_34_with_the_panel() {
        let (text, color) = render(1.3).expect("frame");
        assert_eq!(text.lines().count(), 34);
        assert!(text.lines().all(|l| l.chars().count() == 100));
        assert_eq!(color.lines().count(), 34);
        assert!(text.contains(" X-Y MODE "));
        assert!(text.contains("RATIO 1:2"));
    }

    #[test]
    fn negative_and_non_finite_t_throw_like_the_original() {
        assert!(render(-1.0).is_err());
        assert!(render(f64::NAN).is_err());
        assert!(render(f64::INFINITY).is_err());
    }
}
