//! Braille dots: a cell is 2×4 dots, so a drawing sampled on dots moves and
//! scales by less than a cell. Shared by the cat and the eye.

/// Braille bit of each dot, by row then column.
pub const BITS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// One braille cell at `(cx, cy)` (in cells). `ink(dx, dy)` says which of
/// `parts`, if any, covers the dot `(dx, dy)` (in dots: `cx * 2 + i`,
/// `cy * 4 + j`). Returns the glyph and the part most of its dots belong to;
/// on a tie the later one in `parts` wins. `None` for an empty cell.
pub fn cell<P: Copy + PartialEq>(
    cx: i32,
    cy: i32,
    parts: &[P],
    mut ink: impl FnMut(i32, i32) -> Option<P>,
) -> Option<(char, P)> {
    debug_assert!(parts.len() <= 8, "at most one vote per dot");
    let mut bits = 0;
    let mut votes = [0u8; 8];
    for (j, row) in BITS.iter().enumerate() {
        for (i, bit) in row.iter().enumerate() {
            let (dx, dy) = (cx * 2 + i as i32, cy * 4 + j as i32);
            let Some(part) = ink(dx, dy) else {
                continue;
            };
            let Some(k) = parts.iter().position(|&q| q == part) else {
                continue;
            };
            bits |= bit;
            votes[k] += 1;
        }
    }
    if bits == 0 {
        return None;
    }
    // `max_by_key` keeps the last maximum, which is the tie rule asked for.
    let (k, _) = parts.iter().enumerate().max_by_key(|&(k, _)| votes[k])?;
    Some((char::from_u32(0x2800 + bits)?, parts[k]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_ink_is_no_cell_and_all_ink_is_a_full_cell() {
        assert_eq!(cell(0, 0, &[0u8], |_, _| None), None);
        assert_eq!(cell(0, 0, &[0u8], |_, _| Some(0)), Some(('⣿', 0)));
    }

    #[test]
    fn a_tie_goes_to_the_later_part() {
        // Column 0 is one part's four dots, column 1 the other's.
        let ink = |dx, _: i32| Some(u8::from(dx > 0));
        assert_eq!(cell(0, 0, &[0u8, 1u8], ink), Some(('⣿', 1)));
    }
}
