//! `aegis --toggle`: one key that shows and hides aegis as a floating window.
//!
//! niri cannot minimize a window, and parking it on a spare workspace would
//! leave that workspace in the bar and the overview. So hiding is closing, and
//! showing starts aegis again where it was (`--resume`, see `view`):
//!
//! - on the focused workspace: close it
//! - on another workspace: bring it here
//! - nowhere: open it
//!
//! The window rule in niri's config makes it float and lets it choose its
//! size, so it opens at the right one. Where the user leaves it is remembered
//! per monitor in `window.json` and put back, since hiding closes it.

use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

pub const APP_ID: &str = "aegis";
/// Share of the screen it takes when brought to another monitor, in percent.
/// Also its size the first time it opens.
const SIZE: (f64, f64) = (70.0, 75.0);
const FILE: &str = "window.json";

/// The niri actions one press asks for. `open` is the command that starts it.
/// `known`: the focused monitor has a remembered place, so don't invent one.
pub fn plan(windows: &Value, workspaces: &Value, open: &[String], known: bool) -> Vec<Value> {
    let ours: Vec<&Value> = list(windows)
        .iter()
        .filter(|w| w["app_id"] == APP_ID)
        .collect();
    let spaces = list(workspaces);
    let here = spaces.iter().find(|w| w["is_focused"] == true);
    let (Some(first), Some(here)) = (ours.first(), here) else {
        return vec![json!({"Spawn": {"command": open}})];
    };
    let shown: Vec<Value> = ours
        .iter()
        .filter(|w| w["workspace_id"] == here["id"])
        .map(|w| json!({"CloseWindow": {"id": w["id"]}}))
        .collect();
    if !shown.is_empty() {
        return shown;
    }
    let id = &first["id"];
    let mut out = vec![json!({"MoveWindowToWorkspace": {
        "window_id": id, "reference": {"Id": here["id"]}, "focus": false
    }})];
    // A size for one monitor can be wider than the other.
    let from = spaces.iter().find(|w| w["id"] == first["workspace_id"]);
    if !known && first["is_floating"] == true && from.is_none_or(|f| f["output"] != here["output"])
    {
        out.push(json!({"SetWindowWidth": {"id": id, "change": {"SetProportion": SIZE.0}}}));
        out.push(json!({"SetWindowHeight": {"id": id, "change": {"SetProportion": SIZE.1}}}));
        out.push(json!({"CenterWindow": {"id": id}}));
    }
    out.push(json!({"FocusWindow": {"id": id}}));
    out
}

/// One press. `foot_ini` is the terminal's config, used when it exists.
pub fn run(data_dir: &Path, foot_ini: &Path) -> io::Result<()> {
    let path = socket()?;
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let mut open = ["foot", "--app-id", APP_ID].map(String::from).to_vec();
    if foot_ini.exists() {
        open.push(format!("--config={}", foot_ini.display()));
    }
    let (windows, workspaces) = state(&path)?;
    let mut places = load(data_dir);
    if note(&mut places, &windows, &workspaces) {
        save(data_dir, &places);
    }
    let here = list(&workspaces)
        .iter()
        .find(|w| w["is_focused"] == true)
        .and_then(|w| w["output"].as_str());
    let place = here.and_then(|o| places.get(o));
    if let Some((w, h)) = match place.and_then(size_of) {
        Some(size) => Some(size),
        None => first_size(&ask(&path, &json!("FocusedOutput"))?["FocusedOutput"]),
    } {
        open.push(format!("--window-size-pixels={w}x{h}"));
    }
    open.extend([exe, "--resume".into()]);
    let before = find(&windows).and_then(|w| output_of(w, &workspaces));
    for action in plan(&windows, &workspaces, &open, place.is_some()) {
        ask(&path, &json!({ "Action": action }))?;
    }
    // Opened here, or brought from another monitor: back to its place.
    if let Some(place) = place.filter(|_| before != here) {
        // A new window takes a moment to appear.
        for _ in 0..150 {
            let windows = ask(&path, &json!("Windows"))?["Windows"].take();
            if let Some(w) = find(&windows) {
                for action in put_back(w, place) {
                    ask(&path, &json!({ "Action": action }))?;
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}

/// Remember where the window is, for when aegis quits by itself (`q`).
/// Nothing to do outside niri.
pub fn remember(data_dir: &Path) {
    let Ok((windows, workspaces)) = socket().and_then(|p| state(&p)) else {
        return;
    };
    let mut places = load(data_dir);
    if note(&mut places, &windows, &workspaces) {
        save(data_dir, &places);
    }
}

fn socket() -> io::Result<String> {
    std::env::var("NIRI_SOCKET")
        .map_err(|_| io::Error::other("--toggle needs niri ($NIRI_SOCKET is not set)"))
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

fn find(windows: &Value) -> Option<&Value> {
    list(windows).iter().find(|w| w["app_id"] == APP_ID)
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
    let id = &window["id"];
    let mut out = vec![json!({"MoveFloatingWindow": {
        "id": id, "x": {"AdjustFixed": x - now[0]}, "y": {"AdjustFixed": y - now[1]}
    }})];
    // Opened at its size already, unless the window rule sets another.
    if w != now[2] {
        out.push(json!({"SetWindowWidth": {"id": id, "change": {"SetFixed": w as i32}}}));
    }
    if h != now[3] {
        out.push(json!({"SetWindowHeight": {"id": id, "change": {"SetFixed": h as i32}}}));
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
    let mut sock = UnixStream::connect(path)?;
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

    fn press(windows: Value) -> Vec<Value> {
        let spaces = json!([
            {"id": 1, "output": "DP-1", "is_focused": true},
            {"id": 3, "output": "DP-1", "is_focused": false},
            {"id": 11, "output": "HDMI-A-1", "is_focused": false},
        ]);
        plan(&windows, &spaces, &["term".into()], false)
    }

    fn window(id: u64, app: &str, workspace: u64) -> Value {
        json!({"id": id, "app_id": app, "workspace_id": workspace, "is_floating": true})
    }

    #[test]
    fn nowhere_opens_it() {
        let got = press(json!([window(4, "firefox", 1)]));
        assert_eq!(got, [json!({"Spawn": {"command": ["term"]}})]);
    }

    #[test]
    fn in_sight_closes_it_and_nothing_else() {
        let got = press(json!([window(4, "firefox", 1), window(14, "aegis", 1)]));
        assert_eq!(got, [json!({"CloseWindow": {"id": 14}})]);
    }

    #[test]
    fn elsewhere_brings_it_and_fits_it_to_another_monitor() {
        let names = |v: Vec<Value>| -> Vec<String> {
            v.iter()
                .map(|a| a.as_object().unwrap().keys().next().unwrap().clone())
                .collect()
        };
        let near = press(json!([window(14, "aegis", 3)]));
        assert_eq!(near[0]["MoveWindowToWorkspace"]["reference"]["Id"], 1);
        assert_eq!(names(near), ["MoveWindowToWorkspace", "FocusWindow"]);
        assert_eq!(
            names(press(json!([window(14, "aegis", 11)]))),
            [
                "MoveWindowToWorkspace",
                "SetWindowWidth",
                "SetWindowHeight",
                "CenterWindow",
                "FocusWindow"
            ]
        );
    }

    #[test]
    fn its_place_is_kept_per_monitor_and_put_back() {
        let spaces = json!([{"id": 1, "output": "DP-1"}]);
        let at = |floating: bool, x: f64, y: f64, w: i32, h: i32| {
            json!({"id": 14, "app_id": "aegis", "workspace_id": 1, "is_floating": floating,
                "layout": {"tile_pos_in_workspace_view": [x, y], "window_size": [w, h]}})
        };
        let mut places = Places::new();
        assert!(note(
            &mut places,
            &json!([at(true, 100.0, 50.0, 900, 600)]),
            &spaces
        ));
        // tiled or maximized: that size is niri's, not the user's
        assert!(!note(
            &mut places,
            &json!([at(false, 0.0, 0.0, 2556, 1436)]),
            &spaces
        ));
        let got = put_back(&at(true, 384.0, 180.0, 1792, 1080), &places["DP-1"]);
        assert_eq!(got[0]["MoveFloatingWindow"]["x"]["AdjustFixed"], -284.0);
        assert_eq!(got[0]["MoveFloatingWindow"]["y"]["AdjustFixed"], -130.0);
        assert_eq!(got[1]["SetWindowWidth"]["change"]["SetFixed"], 900);
        assert_eq!(got[2]["SetWindowHeight"]["change"]["SetFixed"], 600);
        assert!(put_back(&at(true, 0.0, 0.0, 9, 9), &json!("junk")).is_empty());
        // it opens at its size: only the move is left
        assert_eq!(size_of(&places["DP-1"]), Some((900, 600)));
        assert_eq!(
            put_back(&at(true, 0.0, 0.0, 900, 600), &places["DP-1"]).len(),
            1
        );
        let screen = json!({"logical": {"width": 2560, "height": 1440}});
        assert_eq!(first_size(&screen), Some((1792, 1080)));
        assert_eq!(first_size(&Value::Null), None);
    }
}
