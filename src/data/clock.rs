use chrono::{DateTime, Utc};

pub trait Clock {
    fn now(&self) -> DateTime<Utc>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

pub struct FixedClock(pub DateTime<Utc>);

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.0
    }
}

/// The machine's zone, for civil-date grouping (R3).
///
/// `$TZ` first (test seam), then the system's (the `/etc/localtime` symlink, or
/// Windows' setting), then UTC. A wrong zone shifts day boundaries; it never
/// changes a total.
pub fn local_tz() -> chrono_tz::Tz {
    if let Ok(name) = std::env::var("TZ")
        && let Ok(tz) = name.parse()
    {
        return tz;
    }
    #[cfg(windows)]
    if let Ok(name) = iana_time_zone::get_timezone()
        && let Ok(tz) = name.parse()
    {
        return tz;
    }
    #[cfg(not(windows))]
    if let Ok(link) = std::fs::read_link("/etc/localtime")
        && let Some(name) = link.to_str().and_then(|s| s.split("zoneinfo/").nth(1))
        && let Ok(tz) = name.parse()
    {
        return tz;
    }
    chrono_tz::Tz::UTC
}
