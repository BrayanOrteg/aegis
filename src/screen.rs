//! Screen routing. Adding a screen = one `Tab` variant, one `match` arm in
//! `app`, one R7 struct, one key (README).

use ratatui::crossterm::event::KeyCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Today,
    Week,
    Month,
    All,
}

impl Range {
    /// `t w m a` — day, week, month, everything.
    pub fn from_key(code: KeyCode) -> Option<Range> {
        match code {
            KeyCode::Char('t') => Some(Range::Today),
            KeyCode::Char('w') => Some(Range::Week),
            KeyCode::Char('m') => Some(Range::Month),
            KeyCode::Char('a') => Some(Range::All),
            _ => None,
        }
    }
}

/// The five screens of the tab bar, each on its digit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    Energy,
    System,
    Sensors,
    Disk,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Home, Tab::Energy, Tab::System, Tab::Sensors, Tab::Disk];

    pub fn key(self) -> char {
        match self {
            Tab::Home => '0',
            Tab::Energy => '1',
            Tab::System => '2',
            Tab::Sensors => '3',
            Tab::Disk => '4',
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tab::Home => "Inicio",
            Tab::Energy => "Energía",
            Tab::System => "Sistema",
            Tab::Sensors => "Sensores",
            Tab::Disk => "Disco",
        }
    }

    /// Whether this build has the screen yet, and this system what it reads;
    /// the others are drawn dimmed and do not answer.
    pub fn available(self) -> bool {
        match self {
            Tab::Home | Tab::Energy => true,
            Tab::System => cfg!(target_os = "linux"),
            Tab::Sensors => cfg!(any(target_os = "linux", windows)),
            Tab::Disk => false,
        }
    }

    /// Whether it has a view for the mini mode. Home has none: there the
    /// wheel already goes from one to another.
    pub fn mini(self) -> bool {
        matches!(self, Tab::Energy | Tab::System | Tab::Sensors)
    }

    pub fn from_key(code: KeyCode) -> Option<Tab> {
        match code {
            KeyCode::Char(c) => Tab::ALL.into_iter().find(|t| t.key() == c),
            _ => None,
        }
    }
}

/// A level of the Energy tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Live,
    /// The month grid (`t w m`, or a click on the panel's Hoy/Semana/Mes).
    Calendar,
    /// The energy adding up over a range (Enter or a double click on the
    /// calendar, `a` from anywhere).
    Chart,
}

/// Where the user is: the tab, and Energy's path from its root (panel →
/// calendar → chart), which changing tabs never touches. The other tabs keep
/// their own state in their own structs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nav {
    tab: Tab,
    /// Never empty.
    energy: Vec<Screen>,
}

impl Default for Nav {
    fn default() -> Nav {
        Nav::new()
    }
}

impl Nav {
    /// At Home, with Energy on its panel.
    pub fn new() -> Nav {
        Nav {
            tab: Tab::Home,
            energy: vec![Screen::Live],
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Energy's current level, whichever tab is showing.
    pub fn current(&self) -> Screen {
        *self.energy.last().expect("energy path is never empty")
    }

    /// Energy's path, root first.
    pub fn path(&self) -> &[Screen] {
        &self.energy
    }

    /// To `tab`, as it was left. False when it is already there or this
    /// build does not have it.
    pub fn go(&mut self, tab: Tab) -> bool {
        if tab == self.tab || !tab.available() {
            return false;
        }
        self.tab = tab;
        true
    }

    /// What the mini mode shows: the current tab, or Energy when that one has
    /// no view for it.
    pub fn mini(&self) -> Tab {
        if self.tab.mini() {
            self.tab
        } else {
            Tab::Energy
        }
    }

    /// The mini mode's next view, or the one before; it stops at the ends, so
    /// a quick turn of the wheel never lands where it began. False when there
    /// is none.
    pub fn turn(&mut self, down: bool) -> bool {
        let views: Vec<Tab> = Tab::ALL
            .into_iter()
            .filter(|t| t.mini() && t.available())
            .collect();
        let at = views.iter().position(|&t| t == self.mini()).unwrap_or(0);
        let to = if down {
            Some(at + 1)
        } else {
            at.checked_sub(1)
        };
        to.and_then(|i| views.get(i)).is_some_and(|&t| self.go(t))
    }

    /// Energy's `s`: back down to it if it is already on the path (no loops
    /// of panel → calendar → panel → …), else one level deeper.
    pub fn open(&mut self, s: Screen) {
        self.tab = Tab::Energy;
        match self.energy.iter().position(|&x| x == s) {
            Some(i) => self.energy.truncate(i + 1),
            None => self.energy.push(s),
        }
    }

    /// One level up, for an Esc the screen did not use: Energy climbs its
    /// path, and from its root, like any other tab, goes Home. False at
    /// Home, where Esc does nothing.
    pub fn back(&mut self) -> bool {
        match self.tab {
            Tab::Home => false,
            Tab::Energy if self.energy.len() > 1 => {
                self.energy.pop();
                true
            }
            _ => {
                self.tab = Tab::Home;
                true
            }
        }
    }

    /// Straight to Energy's root (`l`).
    pub fn home(&mut self) {
        self.energy.truncate(1);
    }
}

/// Two clicks on the same cell this close together are a double click.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// Turns the click-only mouse stream into single and double clicks. The
/// terminal reports presses only (no motion tracking, see `app::MouseGuard`),
/// so a double click is two presses on one cell within `DOUBLE_CLICK`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clicks {
    last: Option<(std::time::Instant, u16, u16)>,
}

impl Clicks {
    /// Record a press; true when it completes a double click. A third quick
    /// press starts over instead of making a second double.
    pub fn press(&mut self, at: std::time::Instant, col: u16, row: u16) -> bool {
        let double = matches!(self.last, Some((t, c, r))
            if c == col && r == row && at.saturating_duration_since(t) <= DOUBLE_CLICK);
        self.last = if double { None } else { Some((at, col, row)) };
        double
    }
}
