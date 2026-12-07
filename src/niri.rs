//! niri's side of the Linux window (`wayland`): which workspace it is on, and
//! where it goes. Wayland lets no program place its own window; niri does it
//! over its IPC socket. Without niri every call here does nothing.
//!
//! Where the user leaves the window is remembered per monitor in
//! `window.json`, next to the history.

use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const APP_ID: &str = "aegis";
/// Share of the screen it takes the first time, in percent.
const SIZE: (f64, f64) = (70.0, 75.0);
const FILE: &str = "window.json";

#[cfg(unix)]
pub fn connect(path: &str) -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(path)
}

/// Never connects: the type only gives the callers something to read from.
#[cfg(not(unix))]
pub fn connect(_path: &str) -> io::Result<std::net::TcpStream> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The size to open at on the focused monitor, in logical pixels.
pub fn open_size(data_dir: &Path) -> Option<(u32, u32)> {
    let path = socket()?;
    let output = ask(&path, &json!("FocusedOutput")).ok()?["FocusedOutput"].take();
    let places = load(data_dir);
    let place = output["name"].as_str().and_then(|o| places.get(o));
    place.and_then(size_of).or_else(|| first_size(&output))
}

pub fn focused_output() -> Option<String> {
    let output = ask(&socket()?, &json!("FocusedOutput")).ok()?;
    Some(output["FocusedOutput"]["name"].as_str()?.into())
}

/// Write down where the window is.
pub fn remember(data_dir: &Path) {
    let Some((windows, workspaces)) = socket().and_then(|p| state(&p).ok()) else {
        return;
    };
    let mut places = load(data_dir);
    if note(&mut places, &windows, &workspaces) {
        save(data_dir, &places);
    }
}

/// Bring the window to the focused workspace and focus it. False when it was
/// already there, so a toggle hides it; `None` without niri.
pub fn bring(data_dir: &Path) -> Option<bool> {
    let path = socket()?;
    let (windows, workspaces) = state(&path).ok()?;
    let window = find(&windows)?;
    let here = list(&workspaces).iter().find(|w| w["is_focused"] == true)?;
    if window["workspace_id"] == here["id"] {
        return Some(false);
    }
    remember(data_dir);
    let act = |action: Value| ask(&path, &json!({ "Action": action })).ok();
    let id = &window["id"];
    act(json!({"MoveWindowToWorkspace": {
        "window_id": id, "reference": {"Id": here["id"]}, "focus": false
    }}));
    // A size for one monitor can be wider than the other.
    if output_of(window, &workspaces) != here["output"].as_str() && window["is_floating"] == true {
        settle(data_dir.to_owned(), open_size(data_dir));
    }
    act(json!({"FocusWindow": {"id": id}}));
    Some(true)
}

/// Focus the window, wherever it is.
pub fn focus() {
    if let Some(path) = socket()
        && let Ok((windows, _)) = state(&path)
        && let Some(w) = find(&windows)
    {
        let _ = ask(&path, &json!({"Action": {"FocusWindow": {"id": w["id"]}}}));
    }
}

/// Once niri shows the window, take it to its place on that monitor; with no
/// place yet, give it `size` in the middle.
pub fn settle(data_dir: PathBuf, size: Option<(u32, u32)>) {
    let Some(path) = socket() else { return };
    std::thread::spawn(move || {
        // A new window takes a moment to appear.
        for _ in 0..150 {
            let Ok((windows, workspaces)) = state(&path) else {
                return;
            };
            if let Some(w) = find(&windows) {
                let places = load(&data_dir);
                let place = output_of(w, &workspaces).and_then(|o| places.get(o));
                for action in match place {
                    Some(p) => put_back(w, p),
                    None => centre(w, size),
                } {
                    let _ = ask(&path, &json!({ "Action": action }));
                }
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

fn socket() -> Option<String> {
    std::env::var("NIRI_SOCKET").ok()
}

fn state(path: &str) -> io::Result<(Value, Value)> {
    Ok((
        ask(path, &json!("Windows"))?["Windows"].take(),
        ask(path, &json!("Workspaces"))?["Workspaces"].take(),
    ))
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Our own window: another program can use the same app id.
fn find(windows: &Value) -> Option<&Value> {
    list(windows)
        .iter()
        .find(|w| w["app_id"] == APP_ID && w["pid"] == std::process::id())
}

fn output_of<'a>(window: &Value, workspaces: &'a Value) -> Option<&'a str> {
    list(workspaces)
        .iter()
        .find(|w| w["id"] == window["workspace_id"])?["output"]
        .as_str()
}

/// `[x, y, width, height]` of a floating window.
fn place_of(window: &Value) -> Option<[f64; 4]> {
    let l = &window["layout"];
    let (pos, size) = (&l["tile_pos_in_workspace_view"], &l["window_size"]);
    (window["is_floating"] == true).then_some(())?;
    Some([
        pos[0].as_f64()?,
        pos[1].as_f64()?,
        size[0].as_f64()?,
        size[1].as_f64()?,
    ])
}

/// Width and height of a remembered place.
fn size_of(place: &Value) -> Option<(u32, u32)> {
    let [_, _, w, h] = serde_json::from_value::<[f64; 4]>(place.clone()).ok()?;
    (w >= 1.0 && h >= 1.0).then_some((w as u32, h as u32))
}

/// `SIZE` of a monitor, in its logical pixels.
fn first_size(output: &Value) -> Option<(u32, u32)> {
    let side = |key: &str, share: f64| {
        let v = output["logical"][key].as_f64()? * share / 100.0;
        (v >= 1.0).then_some(v as u32)
    };
    Some((side("width", SIZE.0)?, side("height", SIZE.1)?))
}

/// Monitor → `[x, y, width, height]`.
type Places = serde_json::Map<String, Value>;

/// Write down the window's place on its monitor; true when there was one.
fn note(places: &mut Places, windows: &Value, workspaces: &Value) -> bool {
    let Some(w) = find(windows) else { return false };
    let (Some(output), Some(place)) = (output_of(w, workspaces), place_of(w)) else {
        return false;
    };
    places.insert(output.into(), json!(place));
    true
}

fn resize(window: &Value, (w, h): (f64, f64)) -> Vec<Value> {
    let Some(now) = place_of(window) else {
        return Vec::new();
    };
    let id = &window["id"];
    let mut out = Vec::new();
    if w != now[2] {
        out.push(json!({"SetWindowWidth": {"id": id, "change": {"SetFixed": w as i32}}}));
    }
    if h != now[3] {
        out.push(json!({"SetWindowHeight": {"id": id, "change": {"SetFixed": h as i32}}}));
    }
    out
}

/// The actions that take `window` to `place`. The move is relative: niri
/// counts absolute positions from the area the bars leave free, and reports
/// them from the screen's edge.
fn put_back(window: &Value, place: &Value) -> Vec<Value> {
    let Some(now) = place_of(window) else {
        return Vec::new();
    };
    let Ok([x, y, w, h]) = serde_json::from_value::<[f64; 4]>(place.clone()) else {
        return Vec::new();
    };
    let mut out = vec![json!({"MoveFloatingWindow": {
        "id": window["id"], "x": {"AdjustFixed": x - now[0]}, "y": {"AdjustFixed": y - now[1]}
    }})];
    // Opened at its size already, unless a window rule sets another.
    out.extend(resize(window, (w, h)));
    out
}

fn centre(window: &Value, size: Option<(u32, u32)>) -> Vec<Value> {
    let Some((w, h)) = size.filter(|_| place_of(window).is_some()) else {
        return Vec::new();
    };
    let mut out = resize(window, (w.into(), h.into()));
    if !out.is_empty() {
        out.push(json!({"CenterWindow": {"id": window["id"]}}));
    }
    out
}

fn load(data_dir: &Path) -> Places {
    std::fs::read_to_string(data_dir.join(FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Losing this costs a resize, so a failed write is not worth an error.
fn save(data_dir: &Path, places: &Places) {
    let _ = std::fs::write(data_dir.join(FILE), json!(places).to_string());
}

/// One request, one reply.
fn ask(path: &str, request: &Value) -> io::Result<Value> {
    let mut sock = connect(path)?;
    writeln!(sock, "{request}")?;
    let mut line = String::new();
    BufReader::new(sock).read_line(&mut line)?;
    let mut reply: Value = serde_json::from_str(&line)?;
    match reply.get_mut("Ok") {
        Some(v) => Ok(v.take()),
        None => Err(io::Error::other(format!("niri: {}", line.trim()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_place_is_kept_per_monitor_and_put_back() {
        let spaces = json!([{"id": 1, "output": "DP-1"}]);
        let at = |floating: bool, x: f64, y: f64, w: i32, h: i32| {
            json!({"id": 14, "app_id": "aegis", "pid": std::process::id(),
                "workspace_id": 1, "is_floating": floating,
                "layout": {"tile_pos_in_workspace_view": [x, y], "window_size": [w, h]}})
        };
        let mut places = Places::new();
        let stranger = json!([{"id": 3, "app_id": "aegis", "pid": 1, "workspace_id": 1}]);
        assert!(!note(&mut places, &stranger, &spaces));
        let open = json!([at(true, 100.0, 50.0, 900, 600)]);
        assert!(note(&mut places, &open, &spaces));
        // tiled or maximized: that size is niri's, not the user's
        let tiled = json!([at(false, 0.0, 0.0, 2556, 1436)]);
        assert!(!note(&mut places, &tiled, &spaces));

        let place = &places["DP-1"];
        let got = put_back(&at(true, 384.0, 180.0, 1792, 1080), place);
        assert_eq!(got[0]["MoveFloatingWindow"]["x"]["AdjustFixed"], -284.0);
        assert_eq!(got[0]["MoveFloatingWindow"]["y"]["AdjustFixed"], -130.0);
        assert_eq!(got[1]["SetWindowWidth"]["change"]["SetFixed"], 900);
        assert_eq!(got[2]["SetWindowHeight"]["change"]["SetFixed"], 600);
        assert!(put_back(&at(true, 0.0, 0.0, 9, 9), &json!("junk")).is_empty());
        // it opens at its size: only the move is left
        assert_eq!(size_of(place), Some((900, 600)));
        assert_eq!(put_back(&at(true, 0.0, 0.0, 900, 600), place).len(), 1);
    }

    #[test]
    fn a_new_monitor_gets_a_share_of_it() {
        let screen = json!({"logical": {"width": 2560, "height": 1440}});
        assert_eq!(first_size(&screen), Some((1792, 1080)));
        assert_eq!(first_size(&Value::Null), None);
    }
}
