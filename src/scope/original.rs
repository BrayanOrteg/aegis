//! The original piece, frame for frame: `pieces/phosphor-scope-xy.js` from
//! ascii-magic-art ("Round Tube XY Scope", https://www.ascii-magic.com/ascii/phosphor-scope-xy),
//! Copyright (c) 2026 ASCII Magic (ascii-magic.com), MIT License — see
//! `vendor/phosphor-scope/LICENSE`.
//!
//! Aegis never shows this frame (its beam is a Lissajous, not a measurement).
//! It is kept as the oracle: it draws through the same `grid` and `tube` code
//! the live screen uses, and `tests/scope_golden.rs` compares it with frames
//! recorded from the JavaScript, so a change to the shared engine that would
//! drift from the original fails a test.

use super::grid::{Dots, Grid, js_round};
use super::tube::{self, Tube, key};
use std::f64::consts::{PI, TAU};

const W: usize = 100;
const H: usize = 34;
const RATIOS: [[f64; 2]; 5] = [[1., 2.], [2., 3.], [3., 4.], [1., 3.], [3., 5.]];
const SEG: f64 = 7.0;
const PERIOD: f64 = SEG * 5.0;

/// The original's frame at `t` seconds (`t >= 0`), as its `{ text, color }`.
pub fn frame(t: f64) -> (String, String) {
    let g = render(t.max(0.0));
    (g.text_rows(), g.color_rows())
}

fn ratio(lt: f64) -> (usize, f64, [f64; 2]) {
    let si = ((lt / SEG).floor() as usize).min(RATIOS.len() - 1);
    (si, (lt % SEG) / SEG, RATIOS[si])
}

fn render(t: f64) -> Grid {
    let tb = Tube::ORIGINAL;
    let mut g = Grid::new(W, H);
    let mut dots = Dots::new(W, H);
    let (si, k, [a, b]) = ratio(t % PERIOD);

    tube::cabinet(&mut g, key::CABINET);
    tb.bezel(&mut g);
    tb.graticule(&mut g);

    // the beam with its afterglow
    let mut trace = |tt: f64, l: u8| {
        let (_, k, [a, b]) = ratio(((tt % PERIOD) + PERIOD) % PERIOD);
        let ph = tt * 0.9;
        let amp = if k < 0.08 {
            k / 0.08
        } else if k > 0.92 {
            (1.0 - k) / 0.08
        } else {
            1.0
        };
        for i in 0..700 {
            let s = (f64::from(i) / 700.0) * TAU;
            let (x, y) = ((a * s + ph).sin(), (b * s).sin());
            dots.plot(
                (tb.cx + x * (tb.rx - 6.0) * amp) * 2.0,
                (tb.cy + y * (tb.ry - 3.0) * amp) * 4.0,
                l,
            );
        }
    };
    trace(t - 0.24, 1);
    trace(t - 0.16, 2);
    trace(t - 0.08, 3);
    trace(t, 4);
    dots.stamp(&mut g, [0, 1, 2, key::BEAM], |x, y| tb.on_face(x, y));

    // control panel
    const PX: i64 = 70;
    g.fill(PX, 2, 28, 30, ' ', None);
    g.heavy_box(PX, 2, 28, 30, key::BEZEL_SHADOW);
    g.text(PX + 2, 2, " X-Y MODE ", key::DISPLAY);
    let turning = !(0.1..=0.9).contains(&k);
    let k_ang = si as f64 * 3.0 + if turning { (t * 8.0).floor() } else { 0.0 };
    tube::knob(&mut g, PX + 4, 4, "CH1 FREQ", k_ang);
    tube::knob(&mut g, PX + 17, 4, "CH2 FREQ", k_ang + 1.0);
    tube::knob(&mut g, PX + 4, 8, "VOLTS", 1.0);
    tube::knob(&mut g, PX + 17, 8, "VOLTS", 1.0);
    tube::knob(&mut g, PX + 4, 12, "INTENS", 2.0);
    tube::knob(&mut g, PX + 17, 12, "FOCUS", 3.0);
    g.text(
        PX + 3,
        16,
        &format!("CH1 {:>4} Hz", 220.0 * a),
        key::DISPLAY,
    );
    g.text(
        PX + 3,
        17,
        &format!("CH2 {:>4} Hz", 220.0 * b),
        key::DISPLAY,
    );
    g.text(
        PX + 3,
        18,
        &format!("RATIO {a}:{b}"),
        if turning { 2 } else { 3 },
    );
    let phase = js_round(((t * 0.9 * 180.0) / PI) % 360.0);
    g.text(PX + 3, 19, &format!("PHASE {phase:>3}°"), key::LABEL);
    g.text(PX + 3, 22, "CH1", key::CABINET);
    g.text(PX + 9, 22, "CH2", key::CABINET);
    g.text(PX + 15, 22, "EXT", key::CABINET);
    g.text(PX + 3, 23, "(●)", key::LABEL);
    g.text(PX + 9, 23, "(●)", key::LABEL);
    g.text(PX + 15, 23, "(●)", key::BEZEL_SHADOW);
    g.text(PX + 3, 26, "POWER", key::CABINET);
    g.text(PX + 10, 26, "●", key::LAMP);
    g.text(PX + 3, 28, "▐████▌ ▐████▌", key::BEZEL_SHADOW);
    g.text(PX + 3, 29, " X-Y    DUAL", key::LABEL);
    g
}
