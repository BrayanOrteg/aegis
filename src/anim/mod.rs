//! The only two effects (TP §9): **tide** (the crest of a bar) and **glitch**
//! (the gap marker). Both are pure functions of a phase counter, so snapshots
//! freeze them by freezing the phase.
//!
//! Focus-based freezing is deliberately absent: it needs terminal focus
//! reporting, which the design allows assuming away, and nothing here spins
//! faster than the 500 ms tick.

#[derive(Default)]
pub struct Anim {
    phase: u64,
}

impl Anim {
    /// One tick = one phase step. The phase only changes what the crest and
    /// the gap pattern look like; it never moves a bar's height.
    pub fn advance(&mut self) {
        self.phase = self.phase.wrapping_add(1);
    }

    pub fn phase(&self) -> u64 {
        self.phase
    }
}

/// The crest cell alternates between two block glyphs every second.
pub fn tide(phase: u64) -> char {
    if (phase / 2) % 2 == 1 { '▀' } else { '█' }
}

/// Depth shading of the water below the crest: dense at the bottom, thin at
/// the surface. Same number of cells as a flat fill, so it costs nothing:
/// only the glyph changes, never the height, which is the measured level.
pub fn shade(depth: f64) -> char {
    if depth > 0.75 {
        '█'
    } else if depth > 0.5 {
        '▓'
    } else if depth > 0.25 {
        '▒'
    } else {
        '░'
    }
}

/// A gap's column: deterministic noise, one glyph per cell.
pub fn glitch(phase: u64, cell: usize) -> char {
    const G: [char; 4] = ['░', '▒', '┄', '╱'];
    G[((phase / 2 + cell as u64 * 7) % 4) as usize]
}
