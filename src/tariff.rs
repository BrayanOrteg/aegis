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
//! cop_per_kwh_above = 900
//! label_above = Sample utility A, tarifa plena (nov-2026)
//! ```
//!
//! A rate must parse as a positive number below 100 000 on a line that ends in
//! a newline; anything else leaves it unknown.
//!
//! Which rate is the truth depends on a question aegis cannot answer. The
//! subsidized rate is what the household *pays on average* for the energy it
//! uses; the full rate is what this PC *adds at the margin* once the home has
//! already burned its 173 kWh/month subsistence allowance (a fridge does that
//! before the computer wakes up). `p` shows both instead of picking a fight.

use std::path::Path;

/// Which of the two contract rates is on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Price {
    /// What the subsidized tranche costs: the average-cost reading.
    Subsistence,
    /// What a kWh costs once the household is past subsistence. This is the
    /// default: a fridge spends the 173 kWh allowance before the computer
    /// wakes, so the unsusbsidized rate is what this PC actually adds.
    #[default]
    Full,
}

#[derive(Clone, Debug, Default)]
pub struct Tariff {
    subsistence: Option<f64>,
    full: Option<f64>,
    label_sub: Option<String>,
    label_full: Option<String>,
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
            let value = v.trim();
            match k.trim() {
                "cop_per_kwh" => t.subsistence = price(value),
                "cop_per_kwh_above" => t.full = price(value),
                "label" => t.label_sub = label(value),
                "label_above" => t.label_full = label(value),
                _ => {}
            }
        }
        t
    }

    /// The rate in force for `price`. `cop_per_kwh` is the primary key: a file
    /// that only carries the above-rate is a typo, not a tariff, and money
    /// stays off screen. With one rate configured both readings use it.
    pub fn rate(&self, price: Price) -> Option<f64> {
        let base = self.subsistence?;
        match price {
            Price::Subsistence => Some(base),
            Price::Full => Some(self.full.unwrap_or(base)),
        }
    }

    /// `p` only means something when there are two rates to choose between.
    pub fn two_rates(&self) -> bool {
        self.subsistence.is_some() && self.full.is_some()
    }

    /// `≈ $255`, or `None` when there is no price to multiply by.
    pub fn money(&self, kwh: f64, price: Price) -> Option<String> {
        self.rate(price).map(|r| cop(kwh * r))
    }

    /// The rate in use, so the money on screen is auditable: `@ $500/kWh media`.
    pub fn rate_text(&self, price: Price) -> Option<String> {
        self.rate(price)
            .map(|r| format!("@ {}/kWh {}", cop(r), word(price)))
    }

    /// The same, without `/kWh`: the history header has one line and a
    /// kilowatt-hour price is only ever per kilowatt-hour.
    pub fn rate_short(&self, price: Price) -> Option<String> {
        self.rate(price)
            .map(|r| format!("@ {} {}", cop(r), word(price)))
    }

    pub fn label(&self, price: Price) -> Option<&str> {
        match price {
            Price::Subsistence => self.label_sub.as_deref(),
            Price::Full => self.label_full.as_deref().or(self.label_sub.as_deref()),
        }
    }
}

fn price(v: &str) -> Option<f64> {
    v.parse::<f64>().ok().filter(|r| *r > 0.0 && *r < 100_000.0)
}

fn label(v: &str) -> Option<String> {
    let s: String = v.chars().filter(|c| !c.is_control()).take(48).collect();
    (!s.is_empty()).then_some(s)
}

/// The reading the number answers for, printed with it.
fn word(price: Price) -> &'static str {
    match price {
        Price::Subsistence => "media",
        Price::Full => "marginal",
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
