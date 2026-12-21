//! What fills the disk: a scan of the system's and the home's filesystems, by
//! folders and by kinds of file, and what grew between two of them.
//!
//! The walk runs in a process of its own (`aegis --scan`), only when asked
//! for; its results are kept in `scans/`.

pub mod kinds;
