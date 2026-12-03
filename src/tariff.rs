//! Electricity price in COP: a personal, dated, user-owned number.
//!
//! Aegis measures this PC; the tariff belongs to the household contract, and
//! no code can read that from sysfs. So the price comes from one config file
//! and is never invented: with no file (or an unreadable one) the money
//! sections simply do not exist.
//!
//! Format — `key = value`, unknown keys ignored, order irrelevant:
//!
//! ```text
//! cop_per_kwh = 500
//! label = Sample utility A, subsistencia (nov-2026)
//! ```
//!
//! `cop_per_kwh` must parse as a positive number below 100 000 on a line that
//! ends in a newline; anything else leaves the rate unknown. The subsidized utility-A rate only applies to the
//! household's first 173 kWh of the month, which aegis cannot observe: money
//! shown here is therefore `kWh x rate`, optimistic once the household crosses
//! that step. Documented in README rather than modelled with a fake allowance.

use std::path::Path;

/// A tariff with no price: every money string collapses to `None`.
#[derive(Clone, Debug, Default)]
pub struct Tariff {
    cop_per_kwh: Option<f64>,
    label: Option<String>,
}

impl Tariff {
    pub fn load(path: &Path) -> Tariff {
        // A torn or unreadable file is "no price", never a crash and never a
        // stale guess.
        let Ok(text) = std::fs::read_to_string(path) else {
            return Tariff::default();
        };
        let mut t = Tariff::default();
        // Same rule as the CSV (test 5): an unterminated last line is a write
        // caught in progress, and `500` is not the price the user meant.
        let mut lines = text.lines().collect::<Vec<_>>();
        if !text.ends_with('\n') {
            lines.pop();
        }
        for line in lines {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "cop_per_kwh" => {
                    t.cop_per_kwh = v
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|r| *r > 0.0 && *r < 100_000.0);
                }
                "label" => {
                    let v: String = v
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(48)
                        .collect();
                    if !v.is_empty() {
                        t.label = Some(v);
                    }
                }
                _ => {}
            }
        }
        t
    }

    pub fn rate(&self) -> Option<f64> {
        self.cop_per_kwh
    }

    /// `≈ $255`, or `None` when there is no price to multiply by.
    pub fn money(&self, kwh: f64) -> Option<String> {
        self.cop_per_kwh.map(|r| cop(kwh * r))
    }

    /// The rate in use, so the money on screen is auditable: `@ $500/kWh`.
    pub fn rate_text(&self) -> Option<String> {
        self.cop_per_kwh.map(|r| format!("@ {}/kWh", cop(r)))
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
}

/// Whole pesos, `.` as the thousands separator (Colombian convention).
fn cop(v: f64) -> String {
    let neg = v < 0.0;
    let mut s = (v.abs().round() as i64).to_string();
    let mut out = String::new();
    while s.len() > 3 {
        let cut = s.len() - 3;
        out = format!(".{}{out}", &s[cut..]);
        s.truncate(cut);
    }
    format!("${}{}{}", if neg { "-" } else { "" }, s, out)
}
