//! A short change on screen, eased, that ends by itself. A screen starts one
//! when something changes; the event loop steps it while it can be seen.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    /// Started, and no frame of it drawn yet.
    Due,
    Since(f64),
    #[default]
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    state: State,
    seconds: f64,
    /// How much of it has passed, 0–1.
    at: f64,
}

impl Default for Tween {
    fn default() -> Tween {
        Tween::lasting(Tween::SECONDS)
    }
}

impl Tween {
    /// Long enough to see where a thing went, short enough not to wait.
    pub const SECONDS: f64 = 0.35;

    pub fn lasting(seconds: f64) -> Tween {
        Tween {
            state: State::Done,
            seconds,
            at: 0.0,
        }
    }

    pub fn start(&mut self) {
        self.state = State::Due;
    }

    pub fn running(&self) -> bool {
        self.state != State::Done
    }

    /// To clock time `t`. The first step is its beginning, whenever it comes:
    /// the time the window was hidden does not count.
    pub fn step(&mut self, t: f64) {
        let from = match self.state {
            State::Done => return,
            State::Due => t,
            State::Since(from) => from,
        };
        self.at = ((t - from) / self.seconds).clamp(0.0, 1.0);
        self.state = if self.at < 1.0 {
            State::Since(from)
        } else {
            State::Done
        };
    }

    /// How much of its time has passed, from 0 to 1; 0 before its first step.
    pub fn part(&self) -> f64 {
        match self.state {
            State::Due => 0.0,
            State::Since(_) => self.at,
            State::Done => 1.0,
        }
    }

    /// From 0 to 1, fast and then slow; 1 when there is nothing to change.
    pub fn k(&self) -> f64 {
        match self.state {
            State::Since(_) => 1.0 - (1.0 - self.at).powi(3),
            _ => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_when_it_is_first_drawn_and_ends() {
        let mut t = Tween::default();
        assert!(!t.running());
        assert_eq!(t.k(), 1.0);
        t.start();
        assert!(t.running());
        t.step(50.0);
        assert_eq!(t.k(), 0.0, "from its first frame");
        t.step(50.1);
        assert!(t.k() > 0.3 && t.k() < 1.0);
        t.step(50.0 + Tween::SECONDS);
        assert!(!t.running());
        assert_eq!(t.k(), 1.0);
    }
}
