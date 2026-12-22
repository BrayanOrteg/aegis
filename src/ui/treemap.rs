//! A treemap: one box for each thing, as large as its share. After
//! ascii-magic's `treemap-shuffle`, with its ordered split: neighbours stay
//! together, so the largest is always at the top left.
//!
//! What is too small for a box that can be read shares one with the others
//! that are, and no box is smaller than `MIN`: next to a very large thing,
//! the small ones look somewhat larger than they are. The figures are exact.

use std::ops::Range;

/// The smallest box, in cells.
pub const MIN: (i32, i32) = (12, 3);
/// Boxes at most: more is noise.
const MOST: usize = 12;

/// A box and what is in it: a range of the weights, more than one when they
/// share it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub of: Range<usize>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The boxes of `weights`, from the largest to the smallest, that fill `w`×`h`
/// cells. The ones that weigh nothing have none.
pub fn tiles(weights: &[f64], w: i32, h: i32) -> Vec<Tile> {
    let n = weights.iter().take_while(|&&v| v > 0.0).count();
    let mut out = Vec::new();
    if n == 0 || w < MIN.0 || h < MIN.1 {
        return out;
    }
    let total: f64 = weights[..n].iter().sum();
    let least = total * f64::from(MIN.0 * MIN.1) / f64::from(w * h);
    let alone = weights[..n].iter().take_while(|&&v| v >= least).count();
    let mut alone = alone.clamp(1, MOST);
    if n > alone && n - alone > 1 && alone == MOST {
        alone -= 1; // the last box is for the rest
    }
    let mut items: Vec<(Range<usize>, f64)> =
        (0..alone.min(n)).map(|i| (i..i + 1, weights[i])).collect();
    if alone < n {
        let rest: f64 = weights[alone..n].iter().sum();
        items.push((alone..n, rest.max(least)));
    }
    split(&items, (0, 0, w, h), &mut out);
    out
}

fn split(items: &[(Range<usize>, f64)], (x, y, w, h): (i32, i32, i32, i32), out: &mut Vec<Tile>) {
    let whole = |items: &[(Range<usize>, f64)]| items[0].0.start..items[items.len() - 1].0.end;
    let (wide, tall) = (w >= 2 * MIN.0, h >= 2 * MIN.1);
    if items.len() == 1 || !(wide || tall) {
        let of = whole(items);
        out.push(Tile { of, x, y, w, h });
        return;
    }
    let total: f64 = items.iter().map(|i| i.1).sum();
    // the halves as even as they can be
    let (mut k, mut first) = (1, items[0].1);
    while k < items.len() - 1 && first + items[k].1 / 2.0 < total / 2.0 {
        first += items[k].1;
        k += 1;
    }
    let f = first / total;
    let cut = |all: i32, least: i32| {
        let exact = f64::from(all) * f;
        let cells = (exact.round() as i32).clamp(least, all - least);
        (cells, (f64::from(cells) / f64::from(all) - f).abs())
    };
    let across = wide.then(|| cut(w, MIN.0));
    let down = tall.then(|| cut(h, MIN.1));
    // along the longer side (a cell is twice as tall as wide), unless that
    // side cannot tell the share
    let vertical = match (across, down) {
        (Some(a), Some(d)) if w > h * 2 => a.1 <= d.1 + 0.05,
        (Some(a), Some(d)) => a.1 + 0.05 < d.1,
        (a, _) => a.is_some(),
    };
    let (one, two) = items.split_at(k);
    if let Some((c, _)) = across.filter(|_| vertical) {
        split(one, (x, y, c, h), out);
        split(two, (x + c, y, w - c, h), out);
    } else if let Some((c, _)) = down {
        split(one, (x, y, w, c), out);
        split(two, (x, y + c, w, h - c), out);
    }
}

/// The part of a map that is on screen: `x`, `y`, width and height, each a
/// share of the whole.
pub type View = (f64, f64, f64, f64);

pub const ALL: View = (0.0, 0.0, 1.0, 1.0);

/// From one view to another.
pub fn between(a: View, b: View, k: f64) -> View {
    let mix = |a: f64, b: f64| a + (b - a) * k;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), mix(a.3, b.3))
}

/// A tile as a view of its map.
pub fn view_of(t: &Tile, w: i32, h: i32) -> View {
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    (
        f64::from(t.x) / w,
        f64::from(t.y) / h,
        f64::from(t.w) / w,
        f64::from(t.h) / h,
    )
}

/// The view from which the whole map is seen where `v` is: `view_of`, the
/// other way. A folder's map grows out of its box, and goes back into it.
pub fn inside(v: View) -> View {
    (-v.0 / v.2, -v.1 / v.3, 1.0 / v.2, 1.0 / v.3)
}

/// Where a tile is, seen through `v`.
pub fn seen(t: &Tile, v: View, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let x = |c: i32| ((f64::from(c) - v.0 * f64::from(w)) / v.2).round() as i32;
    let y = |c: i32| ((f64::from(c) - v.1 * f64::from(h)) / v.3).round() as i32;
    let (x0, y0) = (x(t.x), y(t.y));
    (x0, y0, x(t.x + t.w) - x0, y(t.y + t.h) - y0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every cell is in one box, and no box is too small.
    fn sound(tiles: &[Tile], w: i32, h: i32) {
        let mut hits = vec![0; (w * h) as usize];
        for t in tiles {
            assert!(t.w >= MIN.0 && t.h >= MIN.1, "{t:?}");
            for y in t.y..t.y + t.h {
                for x in t.x..t.x + t.w {
                    hits[(y * w + x) as usize] += 1;
                }
            }
        }
        assert!(hits.iter().all(|&n| n == 1), "{tiles:?}");
    }

    #[test]
    fn they_fill_the_map_at_any_size() {
        let some: [&[f64]; 5] = [
            &[1.0],
            &[93.0, 5.4, 1.6],
            &[5.0, 5.0, 5.0, 5.0],
            &[40.0, 20.0, 10.0, 9.0, 8.0, 3.0, 2.0, 1.0, 1.0, 0.1, 0.0],
            &[1.0; 300],
        ];
        for weights in some {
            for w in MIN.0..130 {
                for h in MIN.1..50 {
                    let tiles = tiles(weights, w, h);
                    sound(&tiles, w, h);
                    assert!(tiles.len() <= MOST);
                    // in order, and none is lost
                    let n = weights.iter().filter(|&&v| v > 0.0).count();
                    let of: Vec<usize> = tiles.iter().flat_map(|t| t.of.clone()).collect();
                    assert_eq!(of, (0..n).collect::<Vec<_>>());
                }
            }
        }
    }

    #[test]
    fn a_box_is_as_large_as_its_share() {
        let weights = [40.0, 30.0, 20.0, 10.0];
        for t in tiles(&weights, 100, 40) {
            let share = f64::from(t.w * t.h) / 4000.0;
            assert!((share - weights[t.of.start] / 100.0).abs() < 0.03, "{t:?}");
        }
    }

    #[test]
    fn nothing_has_no_boxes() {
        assert_eq!(tiles(&[], 40, 20), []);
        assert_eq!(tiles(&[0.0, 0.0], 40, 20), []);
        assert_eq!(tiles(&[1.0], 11, 20), []);
    }

    #[test]
    fn a_folders_map_comes_out_of_its_box() {
        let tiles = tiles(&[50.0, 30.0, 20.0], 60, 20);
        let (from, whole) = (
            &tiles[1],
            Tile {
                of: 0..1,
                x: 0,
                y: 0,
                w: 60,
                h: 20,
            },
        );
        let v = inside(view_of(from, 60, 20));
        assert_eq!(seen(&whole, v, 60, 20), (from.x, from.y, from.w, from.h));
        let v = view_of(from, 60, 20);
        assert_eq!(seen(from, v, 60, 20), (0, 0, 60, 20));
        assert_eq!(seen(from, ALL, 60, 20), (from.x, from.y, from.w, from.h));
    }
}
