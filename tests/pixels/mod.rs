//! Pictures of the screens, as the window paints them, to look at: tests see
//! neither colours nor balance. Only for ignored tests:
//! `AEGIS_SHOTS=/some/folder cargo test -- --ignored pictures`.

use aegis::theme::Theme;
use aegis::window::surface::{Cells, Surface};
use ratatui::{Frame, Terminal};
use std::io::Write;
use std::sync::Mutex;

/// The desktop's colours when there are some, or a made-up palette far from
/// aegis's own.
fn dynamic() -> Theme {
    let dms = aegis::theme::dms::default_path();
    let mut theme = Theme::load(dms);
    theme.start_fixed();
    theme.toggle();
    theme
}

/// `name.ppm` and `name-dyn.ppm`, in the two palettes. `draw` gets the
/// theme and the frame, without the tab bar.
pub fn save(name: &str, (w, h): (u16, u16), draw: impl Fn(&Theme, &mut Frame)) {
    let Ok(folder) = std::env::var("AEGIS_SHOTS") else {
        return;
    };
    let fixed = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    for (theme, end) in [(fixed, ""), (dynamic(), "-dyn")] {
        let surface = Box::leak(Box::new(Mutex::new(Surface::new(1.0))));
        let (pw, ph) = Surface::size_for((w.into(), h.into()), 1.0, false);
        surface
            .lock()
            .unwrap()
            .layout(pw as usize, ph as usize, 1.0, false);
        let cells = Cells {
            surface,
            flush: |_: &mut Surface| {},
        };
        let mut term = Terminal::new(cells).unwrap();
        term.draw(|f| {
            let back = aegis::modules::screen(&theme);
            f.render_widget(ratatui::widgets::Block::default().style(back), f.area());
            draw(&theme, f)
        })
        .unwrap();
        let s = surface.lock().unwrap();
        let mut out = format!("P6 {} {} 255\n", s.w, s.h).into_bytes();
        for p in &s.px {
            out.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        let path = format!("{folder}/{name}{end}.ppm");
        std::fs::File::create(path)
            .unwrap()
            .write_all(&out)
            .unwrap();
    }
}
