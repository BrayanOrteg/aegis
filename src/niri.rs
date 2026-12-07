//! The connection to niri's IPC socket. niri only exists on Linux; elsewhere
//! connecting fails and the callers do what they do without niri.

use std::io;

#[cfg(unix)]
pub fn connect(path: &str) -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(path)
}

/// Never connects: the type only gives the callers something to read from.
#[cfg(not(unix))]
pub fn connect(_path: &str) -> io::Result<std::net::TcpStream> {
    Err(io::ErrorKind::Unsupported.into())
}
