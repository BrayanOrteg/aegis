//! What fills the disk: a scan of the system's and the home's filesystems, by
//! folders and by kinds of file, and what grew between two of them.
//!
//! The walk runs in a process of its own (`aegis --scan`), only when asked
//! for; its results are kept in `scans/`.

pub mod growth;
pub mod kinds;
pub mod run;
#[cfg(any(target_os = "linux", windows))]
pub mod scan;
pub mod store;

/// A folder smaller than this is not kept: it is in its parent's "lo demás".
pub const MIN_FOLDER: u64 = 1 << 20;
/// Nor is a file smaller than this.
pub const MIN_FILE: u64 = 100 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Folder {
        /// All the files in it, at any depth.
        files: u64,
    },
    File,
    /// A folder that could not be opened.
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub depth: u16,
    /// Blocks in use, with everything that is inside.
    pub bytes: u64,
    pub what: What,
    /// Fit to be shown and saved (`scan::clean`).
    pub name: String,
}

/// One scan. The tree is a list in walking order: a folder, then all that is
/// in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    /// When it ended, in Unix time.
    pub at: i64,
    /// What the filesystems said was in use then.
    pub used: u64,
    pub files: u64,
    /// Folders that could not be opened, those that are not in the tree too.
    pub denied: u64,
    pub kinds: [u64; kinds::N],
    /// The first one is `/`.
    pub nodes: Vec<Node>,
}

impl Scan {
    /// All that was counted.
    pub fn total(&self) -> u64 {
        self.nodes.first().map_or(0, |n| n.bytes)
    }

    /// What is directly in the folder `i`, in walking order.
    pub fn children(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let depth = self.nodes.get(i).map_or(u16::MAX, |n| n.depth);
        let below = self.nodes.iter().enumerate().skip(i + 1);
        below
            .take_while(move |(_, n)| n.depth > depth)
            .filter(move |(_, n)| n.depth == depth + 1)
            .map(|(j, _)| j)
    }

    /// The folder that `path` leads to from `/`, or as far as it exists, and
    /// how many of its names do.
    pub fn follow(&self, path: &[String]) -> (usize, usize) {
        let mut at = 0;
        for (n, name) in path.iter().enumerate() {
            let next = self.children(at).find(|&j| {
                let node = &self.nodes[j];
                node.name == *name && matches!(node.what, What::Folder { .. })
            });
            match next {
                Some(j) => at = j,
                None => return (at, n),
            }
        }
        (at, path.len())
    }
}
