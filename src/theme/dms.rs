//! Reader for `~/.cache/dms/dms-colors.json` (dynamic theme).
//!
//! Verified schema: top-level `mode` ("dark"/"light"), `colors.{dark,light}` of
//! Material-You keys, and `dank16.colorN.{dark,light,default}` hex. Every field
//! is `Option`, unknown keys are ignored, hex may carry `#`. A parse failure
//! returns `None` and the caller keeps the last good palette (R6).

use crate::theme::{Role, Roles, palette};
use ratatui::style::Color;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
struct File {
    mode: Option<String>,
    colors: Option<ByMode>,
}

#[derive(Deserialize)]
struct ByMode {
    dark: Option<Variant>,
    light: Option<Variant>,
}

#[derive(Deserialize, Default)]
struct Variant {
    background: Option<String>,
    on_background: Option<String>,
    on_surface_variant: Option<String>,
    primary: Option<String>,
    primary_container: Option<String>,
    secondary: Option<String>,
    tertiary: Option<String>,
    error: Option<String>,
}

/// Relative to `$HOME`; `$DMS_COLORS` overrides the whole path (test seam).
pub fn default_path() -> PathBuf {
    if let Ok(p) = std::env::var("DMS_COLORS") {
        return PathBuf::from(p);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache/dms/dms-colors.json")
}

/// Roles plus a bitmask of which roles came from the file (rest are the fixed
/// palette, so a partial file still yields a complete table).
pub fn parse(text: &str) -> Option<(Roles, u8)> {
    let f: File = serde_json::from_str(text).ok()?;
    let by = f.colors?;
    // A mode the file does not carry falls back to the other one, not to error.
    let v = if f.mode.as_deref() == Some("light") {
        by.light.or(by.dark)?
    } else {
        by.dark.or(by.light)?
    };

    let mut roles = palette::FIXED;
    let mut src = 0u8;
    let map = [
        (Role::Bg, &v.background),
        (Role::Fg, &v.on_background),
        (Role::Dim, &v.on_surface_variant),
        (Role::Accent, &v.primary),
        (Role::Ok, &v.secondary),
        (Role::Warn, &v.tertiary),
        (Role::Critical, &v.error),
        (Role::ChartFill, &v.primary_container),
    ];
    for (role, field) in map {
        if let Some(c) = field.as_deref().and_then(from_hex) {
            roles.set(role, c);
            src |= 1 << role.idx();
        }
    }
    Some((roles, src))
}

fn from_hex(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    let v = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}
