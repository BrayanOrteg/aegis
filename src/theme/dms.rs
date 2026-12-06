//! Reader for `~/.cache/dms/dms-colors.json` (dynamic theme).
//!
//! Verified schema: top-level `mode` ("dark"/"light"), `colors.{dark,light}` of
//! Material-You keys, and `dank16.colorN.{dark,light,default}` hex. Every field
//! is `Option`, unknown keys are ignored, hex may carry `#`. A parse failure
//! returns `None` and the caller keeps the last good palette (R6).
//!
//! Structure (bg, fg, dim, accent, fill, border, off) comes from the Material
//! roles. The semantic hues come from `dank16`, the terminal palette DMS
//! derives from the same wallpaper: its red, green and yellow are already
//! tuned to it. A hue `dank16` lacks (orange, cyan) is the fixed one,
//! harmonized toward `primary` (see `color::harmonize`).

use crate::theme::color::{harmonize, mix};
use crate::theme::{Role, Roles, palette};
use ratatui::style::Color;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Deserialize)]
struct File {
    mode: Option<String>,
    colors: Option<ByMode>,
    dank16: Option<HashMap<String, Dank>>,
}

#[derive(Deserialize)]
struct Dank {
    dark: Option<String>,
    light: Option<String>,
    default: Option<String>,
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
    error: Option<String>,
    outline: Option<String>,
    outline_variant: Option<String>,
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
pub fn parse(text: &str) -> Option<(Roles, u16)> {
    let f: File = serde_json::from_str(text).ok()?;
    let by = f.colors?;
    let light = f.mode.as_deref() == Some("light");
    // A mode the file does not carry falls back to the other one, not to error.
    let v = if light {
        by.light.or(by.dark)?
    } else {
        by.dark.or(by.light)?
    };
    let dank = |n: u8| -> Option<Color> {
        let d = f.dank16.as_ref()?.get(&format!("color{n}"))?;
        let pick = if light { &d.light } else { &d.dark };
        pick.as_deref().or(d.default.as_deref()).and_then(from_hex)
    };
    let (red, green, yellow) = (dank(1), dank(2), dank(3));

    let mut roles = palette::FIXED;
    let mut src = 0u16;
    let mut put = |role: Role, c: Option<Color>| {
        if let Some(c) = c {
            roles.set(role, c);
            src |= 1 << role.idx();
        }
    };
    let hex = |f: &Option<String>| f.as_deref().and_then(from_hex);
    put(Role::Bg, hex(&v.background));
    put(Role::Fg, hex(&v.on_background));
    put(Role::Dim, hex(&v.on_surface_variant));
    put(Role::Accent, hex(&v.primary));
    put(Role::ChartFill, hex(&v.primary_container));
    put(Role::Border, hex(&v.outline_variant));
    put(Role::Off, hex(&v.outline));
    put(Role::Critical, hex(&v.error).or(red));
    put(Role::Ok, green);
    put(Role::Highlight, yellow);
    // dank16 has no orange: halfway between its red and its yellow.
    put(Role::Warn, red.zip(yellow).map(|(r, y)| mix(r, y, 0.5)));
    // Whatever is still fixed turns toward the wallpaper's primary.
    if let Some(primary) = hex(&v.primary) {
        for role in [
            Role::Ok,
            Role::Warn,
            Role::Critical,
            Role::Info,
            Role::Highlight,
        ] {
            if src & (1 << role.idx()) == 0 {
                roles.set(role, harmonize(palette::FIXED.get(role), primary));
                src |= 1 << role.idx();
            }
        }
    }
    Some((roles, src))
}

fn from_hex(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    let v = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}
