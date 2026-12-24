//! What a kWh costs, and in what money: a personal, user-owned number.
//!
//! Aegis measures this PC; the tariff belongs to the household contract, and
//! no code can read that from sysfs. So the price comes from one config file
//! and is never invented: with no file (or an unreadable one) the money
//! sections simply do not exist. `e` on Energy writes it
//! (`modules::energy::price_form`).
//!
//! Format — `key = value`, unknown keys ignored, order irrelevant:
//!
//! ```text
//! currency = COP
//! price_per_kwh = 500
//! label = Example utility, subsidized rate
//! price_per_kwh_above = 900
//! label_above = Example utility, full rate
//! ```
//!
//! `cop_per_kwh` and `cop_per_kwh_above` are the first versions' names, still
//! read. Without `currency` it is COP; one that is not in [`CURRENCIES`] leaves
//! the price unknown, because its figures would be shown as another's.
//!
//! A rate must parse as a positive number below 100 000 on a line that ends in
//! a newline; anything else leaves it unknown.
//!
//! Which rate is the truth depends on a question aegis cannot answer. The
//! subsidized rate is what the household *pays on average* for the energy it
//! uses; the full rate is what this PC *adds at the margin* once the home has
//! already burned its subsistence allowance (a fridge does that
//! before the computer wakes up). `p` shows both instead of picking a fight.

use crate::data::store;
use std::io;
use std::path::Path;

/// How an amount of money is written. Nothing here converts one into another.
#[derive(Debug, PartialEq, Eq)]
pub struct Currency {
    pub code: &'static str,
    /// In Spanish, as the form lists it.
    pub name: &'static str,
    symbol: &'static str,
    /// The symbol goes after the figure.
    after: bool,
    /// Cents are worth showing.
    cents: bool,
    /// `1.234,56` and not `1,234.56`.
    comma: bool,
}

const fn currency(
    code: &'static str,
    name: &'static str,
    symbol: &'static str,
    cents: bool,
    comma: bool,
) -> Currency {
    Currency {
        code,
        name,
        symbol,
        after: false,
        cents,
        comma,
    }
}

/// The ones the form offers. The first is the default.
pub static CURRENCIES: [Currency; 16] = [
    currency("COP", "peso colombiano", "$", false, true),
    currency("USD", "dólar", "US$", true, false),
    Currency {
        after: true,
        ..currency("EUR", "euro", "€", true, true)
    },
    currency("MXN", "peso mexicano", "$", true, false),
    currency("ARS", "peso argentino", "$", true, true),
    currency("CLP", "peso chileno", "$", false, true),
    currency("PEN", "sol peruano", "S/ ", true, false),
    currency("BRL", "real brasileño", "R$ ", true, true),
    currency("UYU", "peso uruguayo", "$U ", true, true),
    currency("BOB", "boliviano", "Bs ", true, true),
    currency("PYG", "guaraní", "Gs ", false, true),
    currency("VES", "bolívar", "Bs ", true, true),
    currency("CRC", "colón costarricense", "CRC ", false, true),
    currency("GTQ", "quetzal", "Q", true, false),
    currency("DOP", "peso dominicano", "RD$", true, false),
    currency("GBP", "libra esterlina", "£", true, false),
];

impl Currency {
    /// For a place with no figure beside it.
    pub fn symbol(&self) -> &'static str {
        self.symbol.trim_end()
    }

    /// An amount: `$1.665`, `US$0.28`, `0,28 €`. From a thousand on, cents say
    /// nothing.
    pub fn amount(&self, v: f64) -> String {
        let cents = self.cents && v.abs() < 999.995;
        self.with_decimals(v, if cents { 2 } else { 0 })
    }

    /// The price of a kWh. Where cents count, a rate of 0.1734 is not 0.17.
    pub fn rate(&self, v: f64) -> String {
        if !self.cents {
            return self.amount(v);
        }
        let four = format!("{v:.4}");
        let zeros = four.len() - four.trim_end_matches('0').len();
        self.with_decimals(v, 4 - zeros.min(2))
    }

    /// `v` as short as it can be, for an axis.
    pub fn round(&self, v: f64) -> String {
        let limit = if self.cents { 1000.0 } else { 10.0 };
        if v <= 0.0 || v >= limit {
            return self.with_decimals(v, 0);
        }
        let four = format!("{v:.4}");
        let end = four.trim_end_matches('0').trim_end_matches('.');
        self.with_decimals(v, end.split_once('.').map_or(0, |(_, d)| d.len()))
    }

    fn with_decimals(&self, v: f64, n: usize) -> String {
        let text = format!("{:.n$}", v.abs());
        let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
        let (point, group) = if self.comma { (',', '.') } else { ('.', ',') };
        let mut figure = String::new();
        if v < 0.0 {
            figure.push('-');
        }
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i).is_multiple_of(3) {
                figure.push(group);
            }
            figure.push(c);
        }
        if !part.is_empty() {
            figure.push(point);
            figure.push_str(part);
        }
        if self.after {
            format!("{figure} {}", self.symbol)
        } else {
            format!("{}{figure}", self.symbol)
        }
    }

    /// A rate as it is typed: every decimal it has, no thousands, no symbol.
    pub fn typed(&self, v: f64) -> String {
        let text = v.to_string();
        if self.comma {
            text.replace('.', ",")
        } else {
            text
        }
    }

    /// What someone typed, with a comma or a point: `900`, `0,28`, `0.28`,
    /// `1.050` (a thousand and fifty where the point is for thousands).
    pub fn parse(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        if !text.chars().all(|c| c.is_ascii_digit() || ".,".contains(c)) {
            return None;
        }
        let group = if self.comma { '.' } else { ',' };
        let marks: Vec<(usize, char)> = text
            .char_indices()
            .filter(|(_, c)| !c.is_ascii_digit())
            .collect();
        let twice = |c: char| marks.iter().filter(|m| m.1 == c).count() > 1;
        if twice(if self.comma { ',' } else { '.' }) {
            return None;
        }
        let point = marks.last().copied().filter(|&(at, c)| {
            let thousands = c == group && text.len() - at == 4 && !text.starts_with(['0', c]);
            !thousands && !twice(c)
        });
        let number: String = text
            .char_indices()
            .filter_map(|(i, c)| match point {
                Some((at, _)) if at == i => Some('.'),
                _ => c.is_ascii_digit().then_some(c),
            })
            .collect();
        price(&number)
    }
}

fn find(code: &str) -> Option<&'static Currency> {
    CURRENCIES
        .iter()
        .find(|c| c.code.eq_ignore_ascii_case(code))
}

/// Which of the two contract rates is on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Price {
    /// What the subsidized tranche costs: the average-cost reading.
    Subsistence,
    /// What a kWh costs once the household is past subsistence. This is the
    /// default: a fridge spends the allowance before the computer
    /// wakes, so the unsusbsidized rate is what this PC actually adds.
    #[default]
    Full,
}

#[derive(Clone, Debug)]
pub struct Tariff {
    pub currency: &'static Currency,
    subsistence: Option<f64>,
    full: Option<f64>,
    label_sub: Option<String>,
    label_full: Option<String>,
}

impl Default for Tariff {
    fn default() -> Tariff {
        Tariff {
            currency: &CURRENCIES[0],
            subsistence: None,
            full: None,
            label_sub: None,
            label_full: None,
        }
    }
}

/// What a key of the file is: its name today and its first one.
const KEYS: [(&str, &str); 3] = [
    ("currency", "currency"),
    ("price_per_kwh", "cop_per_kwh"),
    ("price_per_kwh_above", "cop_per_kwh_above"),
];

fn key(line: &str) -> Option<usize> {
    let name = line.split_once('=')?.0.trim();
    KEYS.iter()
        .position(|&(new, old)| name == new || name == old)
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
        // caught in progress, and `50` is not the price the user meant.
        let mut lines = text.lines().collect::<Vec<_>>();
        if !text.ends_with('\n') {
            lines.pop();
        }
        let mut money = Some(t.currency);
        for line in lines {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let value = v.trim();
            match (key(line), k.trim()) {
                (Some(0), _) => money = find(value),
                (Some(1), _) => t.subsistence = price(value),
                (Some(_), _) => t.full = price(value),
                (_, "label") => t.label_sub = label(value),
                (_, "label_above") => t.label_full = label(value),
                _ => {}
            }
        }
        match money {
            Some(c) => t.currency = c,
            None => (t.subsistence, t.full) = (None, None),
        }
        t
    }

    /// The price on screen by default, and the other one when there are two.
    pub fn prices(&self) -> (Option<f64>, Option<f64>) {
        let main = self.rate(Price::Full);
        (main, self.subsistence.filter(|_| self.two_rates()))
    }

    /// Writes `prices` in `path`. Only their lines and the currency's change:
    /// the comments and the labels are the user's.
    pub fn save(
        path: &Path,
        currency: &Currency,
        prices: (Option<f64>, Option<f64>),
    ) -> io::Result<()> {
        let old = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            // there is something, and it would be lost
            Err(e) => return Err(e),
        };
        let (base, above) = match prices {
            (main, None) => (main, None),
            (main, second) => (second, main),
        };
        let values = [
            Some(currency.code.to_string()),
            base.map(|v| v.to_string()),
            above.map(|v| v.to_string()),
        ];
        // a link to a file kept elsewhere stays a link
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
        std::fs::write(&new, edited(&old, &values))?;
        store::replace(&new, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })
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
        self.rate(price).map(|r| self.currency.amount(kwh * r))
    }

    /// The rate in use, so the money on screen is auditable: `@ $500/kWh`, and
    /// which one it is when there are two, `@ $500/kWh media`.
    pub fn rate_text(&self, price: Price) -> Option<String> {
        let text = format!("@ {}/kWh", self.currency.rate(self.rate(price)?));
        Some(if self.two_rates() {
            format!("{text} {}", word(price))
        } else {
            text
        })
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

/// `old` with `values` on the lines of `KEYS`; new ones go at the end.
fn edited(old: &str, values: &[Option<String>; 3]) -> String {
    let line = |i: usize| values[i].as_ref().map(|v| format!("{} = {v}\n", KEYS[i].0));
    let mut done = [false; 3];
    let mut text = String::new();
    for l in old.lines() {
        match key(l) {
            Some(i) if done[i] => {}
            Some(i) => {
                done[i] = true;
                text.extend(line(i));
            }
            None => {
                text.push_str(l);
                text.push('\n');
            }
        }
    }
    text.extend((0..3).filter(|&i| !done[i]).filter_map(line));
    text
}
