//! Where aegis keeps its files. Shared by `aegis` and the Windows sampler.
//!
//! | | Linux | Windows |
//! |---|---|---|
//! | raw CSV | `/var/lib/power-meter/power.csv` | `%LOCALAPPDATA%\aegis\power.csv` |
//! | history | `$XDG_DATA_HOME/aegis` | `%LOCALAPPDATA%\aegis` |
//! | config | `$XDG_CONFIG_HOME/aegis` | `%APPDATA%\aegis` |

use std::path::PathBuf;

/// `$CSV` override is the test seam mirroring the producer (TP §1).
pub fn csv() -> PathBuf {
    match std::env::var("CSV") {
        Ok(p) => PathBuf::from(p),
        Err(_) => os::csv(),
    }
}

pub fn data_dir() -> PathBuf {
    match std::env::var("AEGIS_DATA") {
        Ok(d) => PathBuf::from(d),
        Err(_) => os::data_dir(),
    }
}

/// `$AEGIS_TARIFF` is the test seam. The price is the user's contract, not a
/// measurement, so there is no built-in number: no file, no money on screen.
pub fn tariff() -> PathBuf {
    match std::env::var("AEGIS_TARIFF") {
        Ok(p) => PathBuf::from(p),
        Err(_) => config_dir().join("tariff"),
    }
}

/// The wave's bands (`bands = 40, 80, 150, 230`); defaults without it.
pub fn panel() -> PathBuf {
    config_dir().join("panel")
}

pub fn config_dir() -> PathBuf {
    os::config_dir()
}

#[cfg(not(windows))]
mod os {
    use std::path::PathBuf;

    pub fn csv() -> PathBuf {
        PathBuf::from("/var/lib/power-meter/power.csv") // isolation-gate:allow
    }

    pub fn data_dir() -> PathBuf {
        let xdg = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.is_empty());
        match xdg {
            Some(b) if PathBuf::from(&b).is_absolute() => PathBuf::from(b).join("aegis"),
            Some(b) => {
                eprintln!("warning: XDG_DATA_HOME={b:?} is not absolute; using ~/.local/share");
                home().join(".local/share/aegis")
            }
            None => home().join(".local/share/aegis"),
        }
    }

    pub fn config_dir() -> PathBuf {
        match std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.is_empty() && s.starts_with('/'))
        {
            Some(b) => PathBuf::from(b).join("aegis"),
            None => home().join(".config/aegis"),
        }
    }

    fn home() -> PathBuf {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
    }
}

#[cfg(windows)]
mod os {
    use std::path::PathBuf;

    pub fn csv() -> PathBuf {
        data_dir().join("power.csv")
    }

    pub fn data_dir() -> PathBuf {
        known("LOCALAPPDATA").join("aegis")
    }

    pub fn config_dir() -> PathBuf {
        known("APPDATA").join("aegis")
    }

    /// Windows sets both for every user session.
    fn known(var: &str) -> PathBuf {
        std::env::var_os(var).map_or_else(std::env::temp_dir, PathBuf::from)
    }
}
