//! What grew between two scans: not every folder on the way to it, but the
//! ones that explain it.

use super::{Node, Scan, What};
use std::collections::HashMap;

/// How many are listed.
pub const LISTED: usize = 10;
/// Less than this is not worth a line.
const LEAST: i64 = 1 << 20;

/// How far back to compare.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    Day,
    #[default]
    Week,
    Month,
}

impl Period {
    pub const ALL: [Period; 3] = [Period::Day, Period::Week, Period::Month];

    fn seconds(self) -> i64 {
        let days = match self {
            Period::Day => 1,
            Period::Week => 7,
            Period::Month => 30,
        };
        days * 24 * 3600
    }

    /// The one of `dates` closest to this long before `last`, among those
    /// before it.
    pub fn closest(self, dates: &[i64], last: i64) -> Option<i64> {
        let goal = last - self.seconds();
        let before = dates.iter().copied().filter(|&d| d < last);
        before.min_by_key(|d| (d - goal).abs())
    }
}

/// A folder that grew, or a big file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Its names, from `/`.
    pub path: Vec<String>,
    pub grew: u64,
    pub bytes: u64,
    /// It was not there, or it was too small to be kept.
    pub new: bool,
    pub file: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Growth {
    /// When the older scan was made.
    pub since: i64,
    /// All that was counted, against then.
    pub net: i64,
    /// The largest first.
    pub branches: Vec<Branch>,
}

/// A folder or a big file of the new scan, against the old one.
struct Item {
    at: usize,
    old: Option<usize>,
    path: Vec<String>,
    /// All that grew inside, whatever else shrank.
    gross: i64,
    net: i64,
}

/// The ten branches that explain what grew from `old` to `new`. From `/`
/// down, a folder gives its place to what is in it while one to three of them
/// explain 80 % of its growth; the first levels always do, because "/home
/// grew" says nothing. A folder that was not there is named itself, not by
/// what it has inside.
pub fn growth(old: &Scan, new: &Scan) -> Growth {
    let mut out = Growth {
        since: old.at,
        net: new.total() as i64 - old.total() as i64,
        branches: Vec::new(),
    };
    if old.nodes.is_empty() || new.nodes.is_empty() {
        return out;
    }
    let mut pair = Pair {
        old,
        new,
        gross: vec![0; new.nodes.len()],
    };
    pair.measure(0, Some(0));
    let mut open = vec![pair.item(0, Some(0), Vec::new())];
    let mut done: Vec<Item> = Vec::new();
    while let Some(item) = open.pop() {
        let mut inside = pair.inside(&item);
        inside.sort_by_key(|i| std::cmp::Reverse(i.gross));
        let first: i64 = inside.iter().take(3).map(|i| i.gross).sum();
        let explained = first * 5 >= item.gross * 4;
        let shallow = item.path.len() < 3 && !inside.is_empty();
        // one that shrank as a whole cannot be listed, but what grew in it can
        if item.old.is_some() && (explained || shallow || item.net < LEAST) {
            open.extend(inside);
        } else {
            done.push(item);
        }
    }
    done.retain(|i| i.net >= LEAST);
    done.sort_by(|a, b| b.net.cmp(&a.net).then_with(|| a.path.cmp(&b.path)));
    done.truncate(LISTED);
    out.branches = done
        .into_iter()
        .map(|i| Branch {
            grew: i.net as u64,
            bytes: new.nodes[i.at].bytes,
            new: i.old.is_none(),
            file: new.nodes[i.at].what == What::File,
            path: i.path,
        })
        .collect();
    out
}

struct Pair<'a> {
    old: &'a Scan,
    new: &'a Scan,
    /// Of each node of `new`.
    gross: Vec<i64>,
}

impl Pair<'_> {
    /// What is in the folder `at` of `new`, each with itself in `old`, and by
    /// how much the folder's own files grew. A big file that is only in one of
    /// them is one of those: it may have been there, a little under the size
    /// that is kept.
    fn both(&self, at: usize, old: usize) -> (Vec<(usize, Option<usize>)>, i64) {
        fn key(n: &Node) -> (&str, bool) {
            (&n.name, n.what == What::File)
        }
        let mut was: HashMap<_, usize> = self
            .old
            .children(old)
            .map(|i| (key(&self.old.nodes[i]), i))
            .collect();
        let mut own = self.net(at, Some(old));
        let mut both = Vec::new();
        for i in self.new.children(at) {
            let node = &self.new.nodes[i];
            let old = was.remove(&key(node));
            if old.is_none() && node.what == What::File {
                continue;
            }
            own -= self.net(i, old);
            // nobody knows what a folder that did not open had
            if old.is_none_or(|o| self.old.nodes[o].what != What::Denied) {
                both.push((i, old));
            }
        }
        // the folders that are gone did not make its files shrink
        let gone = was.values().map(|&i| &self.old.nodes[i]);
        let gone = gone.filter(|n| n.what != What::File);
        own += gone.map(|n| n.bytes as i64).sum::<i64>();
        (both, own)
    }

    fn net(&self, at: usize, old: Option<usize>) -> i64 {
        self.new.nodes[at].bytes as i64 - old.map_or(0, |o| self.old.nodes[o].bytes as i64)
    }

    /// Fills `gross` for `at` and everything in it that was in `old` too.
    fn measure(&mut self, at: usize, old: Option<usize>) -> i64 {
        let net = self.net(at, old);
        let gross = match old {
            Some(o) if self.new.nodes[at].what != What::File => {
                let (both, own) = self.both(at, o);
                let inside: i64 = both.into_iter().map(|(i, o)| self.measure(i, o)).sum();
                inside + own.max(0)
            }
            _ => net.max(0),
        };
        self.gross[at] = gross;
        gross
    }

    fn item(&self, at: usize, old: Option<usize>, path: Vec<String>) -> Item {
        Item {
            at,
            old,
            path,
            gross: self.gross[at],
            net: self.net(at, old),
        }
    }

    /// What grew in a folder that was there before.
    fn inside(&self, item: &Item) -> Vec<Item> {
        let Some(old) = item.old else {
            return Vec::new();
        };
        let (both, _) = self.both(item.at, old);
        both.into_iter()
            .filter(|&(i, _)| self.gross[i] > 0)
            .map(|(i, was)| {
                let mut path = item.path.clone();
                path.push(self.new.nodes[i].name.clone());
                self.item(i, was, path)
            })
            .collect()
    }
}
