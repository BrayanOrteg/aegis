//! The window's settings (`window`, next to the tariff) and where it was left
//! (`window-app.json`, next to the history). On Linux the key is the
//! compositor's business, so `hotkey` only exists on Windows.
//!
//! ```text
//! hotkey = ctrl+alt+p
//! opacity = 80
//! ```

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_F1,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Modifiers, key, and how to write it. `None`: `hotkey = none`.
    #[cfg(windows)]
    pub hotkey: Option<(u32, u32, String)>,
    /// Of the background, 0–1.
    pub opacity: f32,
}

impl Config {
    pub fn load(path: &Path) -> Config {
        Config::parse(&std::fs::read_to_string(path).unwrap_or_default())
    }

    /// A line that makes no sense keeps the default.
    pub fn parse(text: &str) -> Config {
        let mut c = Config {
            #[cfg(windows)]
            hotkey: hotkey("ctrl+alt+p"),
            opacity: 0.8,
        };
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let v = v.trim().to_lowercase();
            match k.trim() {
                #[cfg(windows)]
                "hotkey" if v == "none" => c.hotkey = None,
                #[cfg(windows)]
                "hotkey" => c.hotkey = hotkey(&v).or(c.hotkey),
                "opacity" => {
                    if let Ok(p) = v.trim_end_matches('%').trim().parse::<f32>() {
                        c.opacity = (p / 100.0).clamp(0.2, 1.0);
                    }
                }
                _ => {}
            }
        }
        c
    }
}

/// `ctrl+alt+p`, `win+shift+f9`. At least one modifier.
#[cfg(windows)]
fn hotkey(s: &str) -> Option<(u32, u32, String)> {
    let (mut mods, mut key, mut name) = (0, None, Vec::new());
    for part in s.split('+').map(str::trim) {
        let label = match part {
            "ctrl" => (mods |= MOD_CONTROL, "Ctrl").1.to_string(),
            "alt" => (mods |= MOD_ALT, "Alt").1.to_string(),
            "shift" => (mods |= MOD_SHIFT, "Shift").1.to_string(),
            "win" => (mods |= MOD_WIN, "Win").1.to_string(),
            k => {
                let up = k.to_ascii_uppercase();
                let code = match (up.as_bytes(), up.strip_prefix('F')) {
                    ([c], _) if c.is_ascii_alphanumeric() => u32::from(*c),
                    (_, Some(n)) => {
                        let n = n.parse::<u32>().ok().filter(|n| (1..=24).contains(n))?;
                        u32::from(VK_F1) + n - 1
                    }
                    _ => return None,
                };
                if key.replace(code).is_some() {
                    return None;
                }
                up
            }
        };
        name.push(label);
    }
    (mods != 0).then_some((mods, key?, name.join("+")))
}

/// Where the window was left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    /// x, y, width, height when not maximized.
    pub full: Option<[i32; 4]>,
    pub maximized: bool,
    /// The mini window's x, y.
    pub mini: Option<[i32; 2]>,
    pub in_mini: bool,
    /// "It is still here, by the clock" was already said.
    pub hinted: bool,
}

pub fn place_path(data_dir: &Path) -> PathBuf {
    data_dir.join("window-app.json")
}

impl Place {
    pub fn load(path: &Path) -> Place {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        Place {
            full: ints(&v["full"]),
            maximized: v["maximized"] == true,
            mini: ints(&v["mini"]),
            in_mini: v["in_mini"] == true,
            hinted: v["hinted"] == true,
        }
    }

    /// Losing this costs a resize, so a failed write is not worth an error.
    pub fn save(&self, path: &Path) {
        let v = json!({
            "full": self.full,
            "maximized": self.maximized,
            "mini": self.mini,
            "in_mini": self.in_mini,
            "hinted": self.hinted,
        });
        let _ = std::fs::write(path, v.to_string());
    }
}

fn ints<const N: usize>(v: &Value) -> Option<[i32; N]> {
    let all: Option<Vec<i32>> = v
        .as_array()?
        .iter()
        .map(|n| n.as_i64().and_then(|n| n.try_into().ok()))
        .collect();
    all?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_in_percent() {
        assert_eq!(Config::parse("").opacity, 0.8);
        assert_eq!(Config::parse("opacity = 55%\n").opacity, 0.55);
        assert_eq!(Config::parse("opacity = 0").opacity, 0.2);
    }

    #[test]
    #[cfg(windows)]
    fn the_hotkey_and_its_default() {
        let d = Config::parse("");
        let p = (MOD_CONTROL | MOD_ALT, u32::from(b'P'), "Ctrl+Alt+P".into());
        assert_eq!(d.hotkey, Some(p));
        let c = Config::parse("hotkey = Win+Shift+F9\nopacity = 55%\n");
        let f9 = u32::from(VK_F1) + 8;
        assert_eq!(
            c.hotkey,
            Some((MOD_WIN | MOD_SHIFT, f9, "Win+Shift+F9".into()))
        );
        assert_eq!(Config::parse("hotkey = none").hotkey, None);
        for bad in ["p", "ctrl", "ctrl+a+b", "ctrl+ñ", "ctrl+f99", ""] {
            assert_eq!(Config::parse(&format!("hotkey = {bad}")), d, "{bad}");
        }
    }

    #[test]
    fn the_place_survives_a_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let p = place_path(d.path());
        assert_eq!(Place::load(&p), Place::default());
        let place = Place {
            full: Some([-5, 10, 800, 600]),
            mini: Some([1, 2]),
            hinted: true,
            ..Default::default()
        };
        place.save(&p);
        assert_eq!(Place::load(&p), place);
    }
}
