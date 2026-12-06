//! Spanish names for dates: the screens speak the user's language, and the
//! locale of the machine is not something aegis wants to depend on.

use chrono::{Datelike, NaiveDate};

/// Monday first, as the calendar's columns.
pub const DAYS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
pub const DAYS_COL: [&str; 7] = ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"];
pub const MONTHS: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];
pub const MONTHS_SHORT: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];

pub fn weekday(d: NaiveDate) -> &'static str {
    DAYS[d.weekday().num_days_from_monday() as usize]
}

/// `sáb 5 dic`
pub fn date_short(d: NaiveDate) -> String {
    format!(
        "{} {} {}",
        weekday(d),
        d.day(),
        MONTHS_SHORT[d.month0() as usize]
    )
}

/// `sáb 5 de diciembre`
pub fn date_long(d: NaiveDate) -> String {
    format!(
        "{} {} de {}",
        weekday(d),
        d.day(),
        MONTHS[d.month0() as usize]
    )
}

/// `diciembre 2026`
pub fn month_year(d: NaiveDate) -> String {
    format!("{} {}", MONTHS[d.month0() as usize], d.year())
}

/// `hoy`, `ayer`, `hace 3 días`, `en 2 días`.
pub fn ago(d: NaiveDate, today: NaiveDate) -> String {
    match (today - d).num_days() {
        0 => "hoy".into(),
        1 => "ayer".into(),
        -1 => "mañana".into(),
        n if n > 0 => format!("hace {n} días"),
        n => format!("en {} días", -n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_distances() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        assert_eq!(date_short(d), "sáb 5 dic");
        assert_eq!(date_long(d), "sáb 5 de diciembre");
        assert_eq!(month_year(d), "diciembre 2026");
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        assert_eq!(ago(today, today), "hoy");
        assert_eq!(ago(d, today), "ayer");
        assert_eq!(
            ago(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), today),
            "hace 5 días"
        );
    }
}
