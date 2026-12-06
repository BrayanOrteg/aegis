//! Test 6 (torn palette JSON) plus the R6 toggle and the `--dump-theme` shape.
//! No wall clock, no real `~/.cache/dms` file: everything is a temp fixture.

use aegis::theme::palette::FIXED;
use aegis::theme::{Mode, Role, Theme, dms};
use ratatui::style::Color;
use std::fs;
use std::path::Path;

const GOOD: &str = r##"{
  "mode": "dark",
  "colors": {
    "dark": {
      "background": "#10150a",
      "on_background": "#dfe5d2",
      "on_surface_variant": "#c4c9b4",
      "primary": "#e9a823",
      "primary_container": "#5d4200",
      "error": "#ffb4ab",
      "outline": "#8e9380",
      "outline_variant": "#44483a"
    },
    "light": {
      "background": "#f6fce8",
      "primary": "#815c00"
    }
  },
  "dank16": {
    "color0": { "dark": "#10150a" },
    "color1": { "dark": "#ff6040", "light": "#000000" },
    "color2": { "dark": "#62f648" },
    "color3": { "default": "#ffdd38" }
  },
  "unknown_key_ignored": [1, 2, 3]
}"##;

fn write(dir: &Path, body: &str) -> std::path::PathBuf {
    let p = dir.join("dms-colors.json");
    fs::write(&p, body).unwrap();
    p
}

#[test]
fn t6_torn_palette_json_keeps_previous_roles_and_never_panics() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), GOOD);
    let mut t = Theme::load(&path);

    // startup with a parsable file ⇒ dynamic, and every role maps as designed
    assert_eq!(t.mode(), Mode::Dynamic);
    let good = t.roles();
    assert_eq!(good.get(Role::Bg), Color::Rgb(0x10, 0x15, 0x0a));
    assert_eq!(good.get(Role::Fg), Color::Rgb(0xdf, 0xe5, 0xd2));
    assert_eq!(good.get(Role::Accent), Color::Rgb(0xe9, 0xa8, 0x23));
    assert_eq!(good.get(Role::ChartFill), Color::Rgb(0x5d, 0x42, 0x00));
    assert_eq!(good.get(Role::Border), Color::Rgb(0x44, 0x48, 0x3a));
    assert_eq!(good.get(Role::Off), Color::Rgb(0x8e, 0x93, 0x80));
    // semantic hues: dank16's own green and yellow (dark, else default),
    // Material's error, and orange halfway between dank16's red and yellow
    assert_eq!(good.get(Role::Ok), Color::Rgb(0x62, 0xf6, 0x48));
    assert_eq!(good.get(Role::Highlight), Color::Rgb(0xff, 0xdd, 0x38));
    assert_eq!(good.get(Role::Critical), Color::Rgb(0xff, 0xb4, 0xab));
    assert_eq!(good.get(Role::Warn), Color::Rgb(0xff, 0x9f, 0x3c));
    // no cyan in dank16: the fixed one, turned toward primary, still cyan-ish
    let info = good.get(Role::Info);
    assert_ne!(info, FIXED.get(Role::Info));
    let Color::Rgb(r, g, b) = info else { panic!() };
    assert!(g > 0xb0 && b > 0x80 && r < 0x80, "{info:?}");

    // every way a live write can be caught mid-air
    let torn = [
        &GOOD[..GOOD.len() / 2], // truncated
        "{\"mode\":\"dark\",\"colors\":{\"dark\":{\"background\":\"#10",
        "{\"colors\":{\"dark\":{\"primary\":\"not-a-color\"}}}", // parses, bad hex
        "{\"colors\":{}}",
        "{}",
        "",
        "\u{0}\u{1}garbage",
    ];
    for body in torn {
        write(dir.path(), body);
        let changed = t.reload();
        assert!(!changed, "kept palette should not change: {body:?}");
        assert_eq!(t.roles(), good, "last good palette must survive: {body:?}");
    }

    // file vanishing is not a crash either
    fs::remove_file(&path).unwrap();
    assert!(!t.reload());
    assert_eq!(t.roles(), good);
}

#[test]
fn partial_file_falls_back_per_role_and_dump_says_which() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        r##"{"mode":"dark","colors":{"dark":{"background":"123456","primary":"#ABCDEF"}}}"##,
    );
    let t = Theme::load(&path);
    assert_eq!(t.roles().get(Role::Bg), Color::Rgb(0x12, 0x34, 0x56));
    assert_eq!(t.roles().get(Role::Accent), Color::Rgb(0xab, 0xcd, 0xef));
    assert_eq!(t.roles().get(Role::Fg), FIXED.get(Role::Fg)); // absent → fixed
    // a semantic hue the file lacks is the fixed one turned toward primary
    assert_eq!(
        t.roles().get(Role::Critical),
        aegis::theme::color::harmonize(FIXED.get(Role::Critical), Color::Rgb(0xab, 0xcd, 0xef))
    );

    let dump = t.dump();
    assert!(dump.starts_with("mode = dynamic\n"), "{dump}");
    assert!(dump.contains("bg = #123456 (dms)"), "{dump}");
    assert!(dump.contains("accent = #abcdef (dms)"), "{dump}");
    assert!(
        dump.lines().filter(|l| l.contains(" = #")).count() == aegis::theme::N_ROLES,
        "{dump}"
    );
    assert!(dump.contains(&format!("fg = {} (fixed)", hex(FIXED.get(Role::Fg)))));
    assert!(dump.contains("critical = #"), "{dump}");
    assert!(!dump.contains("critical = #ff2e63"), "{dump}");
}

#[test]
fn no_file_means_fixed_mode_and_toggle_is_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = Theme::load(dir.path().join("absent.json"));
    assert_eq!(t.mode(), Mode::Fixed);
    assert_eq!(t.roles(), FIXED);
    t.toggle(); // nothing to toggle to
    assert_eq!(t.mode(), Mode::Fixed);
    let dump = t.dump();
    assert!(dump.starts_with("mode = fixed\n"), "{dump}");
    assert!(!dump.contains("(dms)"), "{dump}");
}

#[test]
fn r6_toggle_switches_back_and_forth_and_survives_a_later_torn_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), GOOD);
    let mut t = Theme::load(&path);
    assert_eq!(t.mode(), Mode::Dynamic);
    t.toggle();
    assert_eq!(t.mode(), Mode::Fixed);
    assert_eq!(t.roles(), FIXED);
    t.toggle();
    assert_eq!(t.mode(), Mode::Dynamic);

    // a broken rewrite must not knock the user out of the mode they chose
    write(dir.path(), "{");
    t.reload();
    assert_eq!(t.mode(), Mode::Dynamic);
    assert_eq!(t.roles().get(Role::Bg), Color::Rgb(0x10, 0x15, 0x0a));
}

#[test]
fn light_mode_reads_the_light_variant() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        r##"{"mode":"light","colors":{"dark":{"background":"#000000"},
            "light":{"background":"#f6fce8","primary":"#815c00"}}}"##,
    );
    let t = Theme::load(&path);
    assert_eq!(t.roles().get(Role::Bg), Color::Rgb(0xf6, 0xfc, 0xe8));
    assert_eq!(t.roles().get(Role::Accent), Color::Rgb(0x81, 0x5c, 0x00));
}

#[test]
fn refresh_reads_only_when_mtime_moves() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), GOOD);
    let mut t = Theme::load(&path);
    assert!(!t.refresh(), "unchanged file must not re-read");

    let stamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
    fs::write(&path, GOOD.replace("#10150a", "#10150b")).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert!(t.refresh(), "new mtime must be picked up");
    assert_eq!(t.roles().get(Role::Bg), Color::Rgb(0x10, 0x15, 0x0b));
}

#[test]
fn parse_rejects_non_object_and_colorsless_input() {
    assert!(dms::parse("[]").is_none());
    assert!(dms::parse(r#"{"mode":"dark"}"#).is_none());
    // structurally valid but not one usable color: `src == 0`, so `Theme`
    // ignores it instead of downgrading to the fallback table
    assert_eq!(dms::parse(r#"{"colors":{"dark":{}}}"#), Some((FIXED, 0)));
}

fn hex(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        other => format!("{other:?}"),
    }
}
