//! Letters that turn until each finds its own, left to right, as on a
//! station's departures board. For a word that has just changed.

const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
/// Letters turning at a time.
const TURNING: f64 = 4.0;

/// The way from `from` to `to`, `k` from 0 to 1. As wide as the wider one.
pub fn text(from: &str, to: &str, k: f64) -> String {
    let n = from.chars().count().max(to.chars().count());
    let wide = |s: &str| s.chars().chain(std::iter::repeat(' ')).take(n).collect();
    let (a, b): (Vec<char>, Vec<char>) = (wide(from), wide(to));
    let front = k * (n as f64 + TURNING);
    let turn = |i: usize| match front - i as f64 {
        done if done >= TURNING || k >= 1.0 => b[i],
        due if due <= 0.0 => a[i],
        past => LETTERS[(i * 7 + (past * 3.0) as usize * 5) % LETTERS.len()] as char,
    };
    (0..n).map(turn).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_from_one_word_to_the_other() {
        let at = |k| text("abierta", "no responde", k);
        assert_eq!(at(0.0).trim_end(), "abierta");
        assert_eq!(at(1.0), "no responde");
        let half = at(0.5);
        assert!(half.starts_with("no r"), "the first ones are there: {half}");
        assert_ne!(half, at(0.55));
        assert_eq!(half.chars().count(), 11);
    }
}
