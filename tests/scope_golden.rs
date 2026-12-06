//! The port against the original: frames recorded from the JavaScript
//! (`node tools/scope-golden.mjs`) must match `scope::original` cell for cell,
//! characters and colors. The same `grid` and `tube` code draws the live
//! screen, so this also guards the shared engine.

use aegis::scope::original;
use serde_json::Value;

#[test]
fn every_recorded_frame_matches_the_original() {
    let raw = include_str!("fixtures/scope/frames.json");
    let frames: Vec<Value> = serde_json::from_str(raw).expect("fixture parses");
    assert_eq!(frames.len(), 8);
    for f in &frames {
        let t = f["t"].as_f64().expect("t");
        let (text, color) = original::frame(t);
        for (name, got, want) in [
            ("text", &text, f["text"].as_str().expect("text")),
            ("color", &color, f["color"].as_str().expect("color")),
        ] {
            if got != want {
                let (row, (g, w)) = got
                    .lines()
                    .zip(want.lines())
                    .enumerate()
                    .find(|(_, (g, w))| g != w)
                    .expect("a differing row");
                let col = g.chars().zip(w.chars()).position(|(a, b)| a != b);
                panic!("t={t}: {name} differs at row {row}, col {col:?}\n got: {g}\nwant: {w}");
            }
        }
    }
}
