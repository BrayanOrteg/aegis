//! Closing an app. Signals go only to processes these tests start.

#![cfg(target_os = "linux")]

use aegis::hw::apps::{App, Key, Rules, Totals, group_as};

/// These are Linux's rules, whatever system runs the tests.
fn group(procs: &[aegis::hw::proc::Proc], totals: &Totals) -> Vec<App> {
    group_as(Rules::Linux, procs, totals)
}
use aegis::hw::close::{Id, Order, Outcome, run};
use aegis::hw::proc::linux::{Ask, Reader, start};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(5);
const SHORT: Duration = Duration::from_millis(400);
const TERM: i32 = 15;
const KILL: i32 = 9;

/// A child that ends with the test, whatever happens.
struct Mine(Child);

impl Drop for Mine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Mine {
    /// A script in a group of its own, as a terminal's job, once it wrote
    /// its first line.
    fn script(code: &str) -> (Mine, String) {
        use std::io::{BufRead, BufReader};
        let mut child = Command::new("bash")
            .args(["-c", code])
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let mut line = String::new();
        let out = child.stdout.take().unwrap();
        BufReader::new(out).read_line(&mut line).unwrap();
        (Mine(child), line.trim().to_string())
    }

    fn id(&self) -> Id {
        id(self.0.id() as i32)
    }

    fn ended_by(&mut self) -> Option<i32> {
        self.0.wait().unwrap().signal()
    }

    fn runs(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

fn id(pid: i32) -> Id {
    let start = start(Path::new("/proc"), pid).expect("it runs");
    Id { pid, start }
}

fn order(force: bool, to: &[Id], all: &[Id]) -> Order {
    Order {
        key: Key::Job(1),
        force,
        to: to.to_vec(),
        all: all.to_vec(),
    }
}

#[test]
fn one_that_obeys() {
    let mut sleep = Mine(Command::new("sleep").arg("60").spawn().unwrap());
    let ids = [sleep.id()];
    let at = Instant::now();
    assert_eq!(run(&order(false, &ids, &ids), LONG), Outcome::Closed);
    assert!(at.elapsed() < LONG / 2, "it does not wait for nothing");
    assert_eq!(sleep.ended_by(), Some(TERM));
    assert_eq!(run(&order(false, &ids, &ids), LONG), Outcome::Gone);
}

#[test]
fn one_that_ignores_it_is_forced() {
    let (mut deaf, _) =
        Mine::script("trap '' TERM; echo ready; while :; do read -t 60 <> <(:); done");
    let ids = [deaf.id()];
    assert_eq!(run(&order(false, &ids, &ids), SHORT), Outcome::Alive);
    assert!(deaf.runs());
    assert_eq!(run(&order(true, &ids, &ids), LONG), Outcome::Closed);
    assert_eq!(deaf.ended_by(), Some(KILL));
}

/// Bash dies of SIGTERM and leaves its child running: the app is closed only
/// when both ended.
#[test]
fn a_script_and_its_child() {
    let script = || Mine::script("sleep 60 & echo $!; wait");
    let (bash, child) = script();
    let (bash, child) = (bash.id(), id(child.parse().unwrap()));
    let all = [bash, child];
    assert_eq!(run(&order(false, &all[..1], &all), SHORT), Outcome::Alive);
    assert_eq!(
        run(&order(false, &[child], &[child]), LONG),
        Outcome::Closed
    );

    let (bash, child) = script();
    let all = [bash.id(), id(child.parse().unwrap())];
    assert_eq!(run(&order(false, &all, &all), LONG), Outcome::Closed);
}

/// The pid is another process' now.
#[test]
fn another_start_gets_nothing() {
    let mut sleep = Mine(Command::new("sleep").arg("60").spawn().unwrap());
    let mut old = sleep.id();
    old.start -= 1;
    for force in [false, true] {
        assert_eq!(run(&order(force, &[old], &[old]), LONG), Outcome::Gone);
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(sleep.runs());
}

/// The whole way: read from `/proc`, made an app, asked and forced. Only this
/// test's processes are in the list.
#[test]
fn from_the_list_to_the_signal() {
    let app = |of: &Mine| -> Option<App> {
        let ask = Ask {
            cpus: 1,
            gpu: None,
            io: false,
        };
        let mut list = Reader::new("/proc".into()).read(1.0, ask);
        let pgrp = of.0.id() as i32;
        list.retain(|p| p.pgrp == pgrp);
        // as if each had a unit of its own, and no terminal
        list.iter_mut().for_each(|p| {
            p.tty = 0;
            p.unit = "/app.slice/app-mine.service".into();
        });
        let apps = group(&list, &Totals::default());
        apps.into_iter().find(|a| a.key == Key::Unit("mine".into()))
    };
    // bash is a launcher here: its child is asked too
    let (launcher, _) = Mine::script("sleep 60 & echo $!; wait");
    let mine = app(&launcher).expect("a row");
    assert_eq!(mine.procs.len(), 2);
    assert_eq!(run(&Order::ask(&mine), LONG), Outcome::Closed);

    let (deaf, _) = Mine::script("trap '' TERM; sleep 60 & echo $!; wait; sleep 60");
    let mine = app(&deaf).expect("a row");
    assert_eq!(run(&Order::ask(&mine), SHORT), Outcome::Alive);
    let mine = app(&deaf).expect("still there");
    assert_eq!(run(&Order::force(&mine), LONG), Outcome::Closed);
}
