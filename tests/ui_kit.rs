use aegis::ui::kit::{Canvas, Line};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

fn rows(buf: &Buffer, w: u16, h: u16) -> Vec<String> {
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

fn empty(w: u16, h: u16) -> Buffer {
    Buffer::empty(Rect::new(0, 0, w, h))
}

#[test]
fn round_box() {
    let mut buf = empty(6, 3);
    Canvas::new(&mut buf, Rect::new(0, 0, 6, 3)).boxed(0, 0, 6, 3, Line::Round, Style::default());
    assert_eq!(rows(&buf, 6, 3), ["╭────╮", "│    │", "╰────╯"]);
}

#[test]
fn heavy_box() {
    let mut buf = empty(4, 2);
    Canvas::new(&mut buf, Rect::new(0, 0, 4, 2)).boxed(0, 0, 4, 2, Line::Heavy, Style::default());
    assert_eq!(rows(&buf, 4, 2), ["┏━━┓", "┗━━┛"]);
    assert_eq!(Line::Double.glyphs()[0], '╔');
    assert_eq!(Line::Light.glyphs()[5], '│');
}

#[test]
fn the_cat_is_drawn_the_same() {
    let mut out = Vec::new();
    for (w, h, t) in [
        (146, 40, 0.0),
        (60, 20, 1.3),
        (44, 14, 2.1),
        (40, 14, 10.6),
        (30, 11, 7.0),
    ] {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        aegis::ui::cat::draw(
            &mut Canvas::new(&mut buf, area),
            (0, 0, i32::from(w), i32::from(h)),
            t,
            aegis::theme::palette::FIXED,
        );
        out.push(format!("== {w}x{h} t={t}"));
        for y in 0..h {
            for x in 0..w {
                let cell = &buf[(x, y)];
                if cell.symbol() != " " {
                    out.push(format!("{x},{y},{},{:?}", cell.symbol(), cell.fg));
                }
            }
        }
    }
    insta::assert_snapshot!("cat", out.join("\n"));
}

#[test]
fn clipping() {
    let mut buf = empty(4, 2);
    let mut c = Canvas::new(&mut buf, Rect::new(0, 0, 4, 2));
    // Box overflows right and bottom; only the top-left corner survives.
    c.boxed(2, 1, 6, 4, Line::Light, Style::default());
    // Text starting left of the canvas shows its visible tail.
    c.text(-2, 0, "ABCD", Style::default());
    assert_eq!(rows(&buf, 4, 2), ["CD  ", "  ┌─"]);
}

#[test]
fn reversed_ranges() {
    let mut buf = empty(5, 5);
    {
        let mut c = Canvas::new(&mut buf, Rect::new(0, 0, 5, 5));
        c.hline(4, 1, 0, '#', Style::default());
        c.vline(2, 4, 1, '|', Style::default());
        assert_eq!((c.width(), c.height()), (5, 5));
    }
    assert_eq!(
        rows(&buf, 5, 5),
        [" ####", "  |  ", "  |  ", "  |  ", "  |  ",]
    );
}

#[test]
fn area_offset() {
    let mut buf = empty(8, 4);
    Canvas::new(&mut buf, Rect::new(2, 1, 4, 2)).boxed(0, 0, 4, 2, Line::Light, Style::default());
    assert_eq!(
        rows(&buf, 8, 4),
        ["        ", "  ┌──┐  ", "  └──┘  ", "        "]
    );
}

#[test]
fn fill_and_style() {
    let mut buf = empty(4, 2);
    let mut c = Canvas::new(&mut buf, Rect::new(0, 0, 4, 2));
    c.fill(1, 0, 3, 2, '.', Style::default().fg(Color::Red));
    c.set(0, 0, 'x', Style::default().fg(Color::Green));
    assert_eq!(rows(&buf, 4, 2), ["x...", " ..."]);
    assert_eq!(buf[(3, 1)].fg, Color::Red);
    assert_eq!(buf[(0, 0)].fg, Color::Green);
    assert_eq!(buf[(0, 1)].fg, Color::Reset);
}
