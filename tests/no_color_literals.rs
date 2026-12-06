//! R6: the UI names roles, never colors. Only `src/theme/` may spell one out,
//! so `c` (fixed ↔ dynamic) recolors every screen and nothing is left behind.

use std::fs;
use std::path::Path;

/// Paths that may hold color literals.
const ALLOWED: [&str; 1] = ["src/theme/"];

const LITERALS: [&str; 6] = [
    "Color::Rgb(",
    "Color::Indexed(",
    "Color::Red",
    "Color::Green",
    "Color::Yellow",
    "Color::Cyan",
];

fn walk(dir: &Path, out: &mut Vec<String>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            let rel = p.to_string_lossy().replace('\\', "/");
            if ALLOWED.iter().any(|a| rel.starts_with(a)) {
                continue;
            }
            for (i, line) in fs::read_to_string(&p).unwrap().lines().enumerate() {
                if LITERALS.iter().any(|l| line.contains(l)) {
                    out.push(format!("{rel}:{}: {}", i + 1, line.trim()));
                }
            }
        }
    }
}

#[test]
fn only_the_theme_names_colors() {
    let mut hits = Vec::new();
    walk(Path::new("src"), &mut hits);
    assert!(
        hits.is_empty(),
        "color literals outside src/theme:\n{}",
        hits.join("\n")
    );
}
