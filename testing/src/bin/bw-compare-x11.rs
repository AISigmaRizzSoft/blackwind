// SPDX-License-Identifier: MIT
//! Draws the same things on two X servers and compares the pixels. Also asks both
//! the same things that apps seldom ask, and compares which ones they refuse.
//!
//!     bw-compare-x11 :1 :2
//!
//! One is ours and the other one that is known to be right.
use bwos::unix::AppMemory;
use std::error::Error;
use std::os::fd::AsFd;
use std::thread::sleep;
use std::time::Duration;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::protocol::dbe::{ConnectionExt as _, SwapAction, SwapInfo};
use x11rb::protocol::glx::ConnectionExt as _;
use x11rb::protocol::present::{self, ConnectionExt as _};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::render::{self, ConnectionExt as _, PictOp, Pictformat, Pointfix, Repeat};
use x11rb::protocol::res::{self, ConnectionExt as _};
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::sync::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::{self, ConnectionExt as _};
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::ErrorKind;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;
const W: u16 = 160;
const H: u16 = 120;

struct Screen {
    c: RustConnection,
    root: u32,
    window: u32,
    /// What everything is drawn on.
    pixmap: u32,
    gc: u32,
    argb: Pictformat,
    rgb: Pictformat,
    a8: Pictformat,
    font: u32,
}

impl Screen {
    fn open(name: &str) -> Res<Screen> {
        // The other one may still be starting.
        let tries = (0..500).map(|_| x11rb::connect(Some(name)).inspect_err(|_| sleep(Duration::from_millis(10))));
        let (c, n) = tries.flatten().next().ok_or("can't connect")?;
        let s = &c.setup().roots[n];
        let (root, visual) = (s.root, s.root_visual);
        let window = c.generate_id()?;
        let aux = CreateWindowAux::new().background_pixel(0x336699).event_mask(EventMask::EXPOSURE);
        c.create_window(24, window, root, 0, 0, W, H, 0, WindowClass::INPUT_OUTPUT, visual, &aux)?;
        c.map_window(window)?;
        c.flush()?;
        while !matches!(c.wait_for_event()?, x11rb::protocol::Event::Expose(_)) {}
        let formats = c.render_query_pict_formats()?.reply()?.formats;
        let find = |depth: u8, alpha: u16| {
            let f = |f: &&render::Pictforminfo| {
                f.depth == depth && f.direct.alpha_mask == alpha && f.direct.red_shift.is_multiple_of(16)
            };
            formats.iter().find(f).map(|f| f.id).ok_or("no such format")
        };
        let (argb, rgb, a8) = (find(32, 255)?, find(24, 0)?, find(8, 255)?);
        let (pixmap, gc, font) = (c.generate_id()?, c.generate_id()?, c.generate_id()?);
        c.create_pixmap(24, pixmap, root, W, H)?;
        c.open_font(font, b"fixed")?;
        c.create_gc(gc, pixmap, &CreateGCAux::new().font(font).graphics_exposures(0))?;
        Ok(Screen { c, root, window, pixmap, gc, argb, rgb, a8, font })
    }

    fn set(&self, aux: &ChangeGCAux) -> Res {
        Ok(self.c.change_gc(self.gc, aux)?.check()?)
    }

    fn color(&self, color: u32) -> Res {
        self.set(&ChangeGCAux::new().foreground(color))
    }

    /// A pixmap with a colorful pattern.
    fn pattern(&self, depth: u8, w: u16, h: u16) -> Res<u32> {
        let p = self.c.generate_id()?;
        self.c.create_pixmap(depth, p, self.root, w, h)?;
        let gc = self.c.generate_id()?;
        self.c.create_gc(gc, p, &CreateGCAux::new())?;
        for y in 0..h {
            for x in 0..w {
                let a = (x as u32 * 37 + y as u32 * 91) & 255;
                let part = |v: u32| (v & 255) * a / 255;
                let color = match depth {
                    1 => (x + y * 3) as u32 / 2 % 2,
                    8 => a,
                    24 => (x as u32 * 1234567).wrapping_add(y as u32 * 7654321) & 0xffffff,
                    _ => a << 24 | part(x as u32 * 20) << 16 | part(y as u32 * 25) << 8 | part(200),
                };
                self.c.change_gc(gc, &ChangeGCAux::new().foreground(color))?;
                self.c.poly_point(CoordMode::ORIGIN, p, gc, &[Point { x: x as i16, y: y as i16 }])?;
            }
        }
        Ok(p)
    }

    fn picture(&self, drawable: u32, format: u32, aux: &render::CreatePictureAux) -> Res<u32> {
        let p = self.c.generate_id()?;
        self.c.render_create_picture(p, drawable, format, aux)?.check()?;
        Ok(p)
    }

    fn solid(&self, red: u16, green: u16, blue: u16, alpha: u16) -> Res<u32> {
        let p = self.c.generate_id()?;
        self.c.render_create_solid_fill(p, render::Color { red, green, blue, alpha })?.check()?;
        Ok(p)
    }

    fn target(&self) -> Res<u32> {
        self.picture(self.pixmap, self.rgb, &Default::default())
    }
}

fn aux() -> render::CreatePictureAux {
    Default::default()
}

fn rect(x: i16, y: i16, width: u16, height: u16) -> Rectangle {
    Rectangle { x, y, width, height }
}

fn arc(x: i16, y: i16, width: u16, height: u16, angle1: i16, angle2: i16) -> Arc {
    Arc { x, y, width, height, angle1, angle2 }
}

fn fix(x: f64, y: f64) -> Pointfix {
    Pointfix { x: (x * 65536.0) as i32, y: (y * 65536.0) as i32 }
}

fn points(list: &[(i16, i16)]) -> Vec<Point> {
    list.iter().map(|(x, y)| Point { x: *x, y: *y }).collect()
}

fn star() -> Vec<Point> {
    points(&[(80, 5), (110, 110), (10, 40), (150, 40), (50, 110)])
}

type Test = (&'static str, fn(&Screen) -> Res);

/// Name, how much a color may differ, how many pixels may differ by more, and
/// what to draw.
const TESTS: &[(u8, usize, Test)] = &[
    (
        0,
        0,
        ("rectangles", |s| {
            s.color(0xff8800)?;
            s.c.poly_fill_rectangle(
                s.pixmap,
                s.gc,
                &[rect(-5, -5, 20, 20), rect(30, 10, 50, 1), rect(150, 100, 50, 50)],
            )?;
            s.color(0x00ff44)?;
            s.c.poly_rectangle(s.pixmap, s.gc, &[rect(10, 30, 40, 20), rect(60, 30, 0, 9), rect(70, 30, 1, 1)])?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("functions", |s| {
            for i in 0..16u32 {
                let x = i as i16 * 10;
                s.set(&ChangeGCAux::new().function(GX::COPY).foreground(0x35a6f0))?;
                s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(x, 0, 10, 30)])?;
                s.set(&ChangeGCAux::new().function(GX::from(i)).foreground(0xc3695a).plane_mask(0xfff0ff))?;
                s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(x, 10, 10, 40)])?;
                s.set(&ChangeGCAux::new().plane_mask(u32::MAX))?;
            }
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("thin lines", |s| {
            s.color(0xffffff)?;
            for i in 0..12i16 {
                let (x, y) = ([20, 0, -20, -7, 13, 19][i as usize % 6], [3, 20, 11, -20, -4, 0][i as usize % 6]);
                let line = points(&[(25 + i % 6 * 25, 30 + i / 6 * 50), (25 + i % 6 * 25 + x, 30 + i / 6 * 50 + y)]);
                s.c.poly_line(CoordMode::ORIGIN, s.pixmap, s.gc, &line)?;
            }
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("lines in one path", |s| {
            s.set(&ChangeGCAux::new().foreground(0xffffff).function(GX::XOR))?;
            s.c.poly_line(CoordMode::ORIGIN, s.pixmap, s.gc, &points(&[(5, 5), (50, 5), (50, 40), (5, 40), (5, 5)]))?;
            s.c.poly_line(CoordMode::PREVIOUS, s.pixmap, s.gc, &points(&[(70, 5), (20, 10), (-20, 10), (30, 30)]))?;
            s.c.poly_segment(
                s.pixmap,
                s.gc,
                &[Segment { x1: 5, y1: 60, x2: 90, y2: 60 }, Segment { x1: 9, y1: 50, x2: 9, y2: 90 }],
            )?;
            Ok(())
        }),
    ),
    (
        0,
        60,
        ("wide lines", |s| {
            for (i, (cap, join)) in [
                (CapStyle::BUTT, JoinStyle::MITER),
                (CapStyle::ROUND, JoinStyle::ROUND),
                (CapStyle::PROJECTING, JoinStyle::BEVEL),
            ]
            .iter()
            .enumerate()
            {
                s.set(&ChangeGCAux::new().foreground(0xffcc00).line_width(8).cap_style(*cap).join_style(*join))?;
                let y = 20 + i as i16 * 35;
                s.c.poly_line(
                    CoordMode::ORIGIN,
                    s.pixmap,
                    s.gc,
                    &points(&[(15, y), (60, y - 10), (50, y + 15), (120, y + 15)]),
                )?;
                s.c.poly_line(CoordMode::ORIGIN, s.pixmap, s.gc, &points(&[(140, y - 5), (140, y + 15)]))?;
            }
            Ok(())
        }),
    ),
    (
        0,
        25,
        ("dashes", |s| {
            s.set(&ChangeGCAux::new().foreground(0xffffff).background(0x0000ff).line_style(LineStyle::ON_OFF_DASH))?;
            s.c.poly_segment(
                s.pixmap,
                s.gc,
                &[Segment { x1: 5, y1: 10, x2: 150, y2: 10 }, Segment { x1: 5, y1: 15, x2: 5, y2: 100 }],
            )?;
            s.c.set_dashes(s.gc, 3, &[6, 2, 1])?;
            s.set(&ChangeGCAux::new().line_style(LineStyle::DOUBLE_DASH))?;
            s.c.poly_line(CoordMode::ORIGIN, s.pixmap, s.gc, &points(&[(20, 30), (100, 30), (100, 80), (20, 80)]))?;
            s.set(&ChangeGCAux::new().line_width(3).line_style(LineStyle::ON_OFF_DASH))?;
            s.c.poly_line(CoordMode::ORIGIN, s.pixmap, s.gc, &points(&[(20, 100), (140, 100)]))?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("polygons", |s| {
            s.color(0xff00ff)?;
            s.c.fill_poly(s.pixmap, s.gc, PolyShape::COMPLEX, CoordMode::ORIGIN, &star())?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("winding polygons", |s| {
            s.set(&ChangeGCAux::new().foreground(0x00ffff).fill_rule(FillRule::WINDING))?;
            s.c.fill_poly(s.pixmap, s.gc, PolyShape::COMPLEX, CoordMode::ORIGIN, &star())?;
            Ok(())
        }),
    ),
    (
        0,
        160,
        ("arcs", |s| {
            s.color(0xffffff)?;
            s.c.poly_arc(
                s.pixmap,
                s.gc,
                &[arc(5, 5, 60, 40, 0, 23040), arc(70, 5, 30, 30, 0, 23040), arc(110, 5, 40, 40, 2880, 8640)],
            )?;
            s.set(&ChangeGCAux::new().line_width(6))?;
            s.c.poly_arc(s.pixmap, s.gc, &[arc(10, 60, 50, 50, 0, 23040), arc(80, 60, 60, 40, 0, 11520)])?;
            Ok(())
        }),
    ),
    (
        0,
        60,
        ("filled arcs", |s| {
            s.color(0x88ff00)?;
            s.c.poly_fill_arc(
                s.pixmap,
                s.gc,
                &[arc(5, 5, 60, 40, 0, 23040), arc(70, 5, 31, 31, 0, 23040), arc(110, 5, 40, 40, 2880, 8640)],
            )?;
            s.set(&ChangeGCAux::new().arc_mode(ArcMode::CHORD))?;
            s.c.poly_fill_arc(s.pixmap, s.gc, &[arc(5, 60, 60, 40, 640, 8000), arc(80, 60, 50, 50, 0, -9000)])?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("tiles and stipples", |s| {
            let (tile, stipple) = (s.pattern(24, 7, 5)?, s.pattern(1, 9, 4)?);
            s.set(
                &ChangeGCAux::new().tile(tile).stipple(stipple).fill_style(FillStyle::TILED).tile_stipple_x_origin(3),
            )?;
            s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(2, 2, 60, 50)])?;
            s.set(&ChangeGCAux::new().fill_style(FillStyle::STIPPLED).foreground(0xff0000).background(0x00ff00))?;
            s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(50, 30, 60, 50)])?;
            s.set(&ChangeGCAux::new().fill_style(FillStyle::OPAQUE_STIPPLED))?;
            s.c.fill_poly(s.pixmap, s.gc, PolyShape::COMPLEX, CoordMode::ORIGIN, &star())?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("clipping", |s| {
            s.color(0xffffff)?;
            s.c.set_clip_rectangles(ClipOrdering::UNSORTED, s.gc, 5, 5, &[rect(0, 0, 30, 30), rect(20, 20, 50, 40)])?;
            s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(0, 0, W, H)])?;
            let mask = s.pattern(1, 40, 30)?;
            s.set(&ChangeGCAux::new().clip_mask(mask).clip_x_origin(100).clip_y_origin(60).foreground(0xffff00))?;
            s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(0, 0, W, H)])?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("copies", |s| {
            let p = s.pattern(24, 50, 40)?;
            s.c.copy_area(p, s.pixmap, s.gc, 0, 0, 5, 5, 50, 40)?;
            s.c.copy_area(p, s.pixmap, s.gc, -10, 20, 60, 5, 50, 40)?;
            // Onto itself.
            s.c.copy_area(s.pixmap, s.pixmap, s.gc, 5, 5, 15, 12, 60, 50)?;
            let b = s.pattern(1, 40, 40)?;
            s.set(&ChangeGCAux::new().foreground(0xff0000).background(0x0000ff))?;
            s.c.copy_plane(b, s.pixmap, s.gc, 3, 0, 100, 60, 37, 40, 1)?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("images", |s| {
            let data: Vec<u8> = (0..30 * 20 * 4u32).map(|i| (i * 7 % 251) as u8).collect();
            s.c.put_image(ImageFormat::Z_PIXMAP, s.pixmap, s.gc, 30, 20, 5, 5, 0, 24, &data)?;
            s.set(&ChangeGCAux::new().foreground(0xffffff).background(0x222222))?;
            s.c.put_image(ImageFormat::XY_BITMAP, s.pixmap, s.gc, 29, 20, 50, 5, 3, 1, &data[..80])?;
            s.c.put_image(ImageFormat::XY_PIXMAP, s.pixmap, s.gc, 30, 10, 90, 5, 0, 24, &data[..24 * 40])?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("text", |s| {
            s.set(&ChangeGCAux::new().foreground(0xffffff).background(0x444400))?;
            s.c.image_text8(s.pixmap, s.gc, 5, 20, b"Hello, World! {}~")?;
            s.c.poly_text8(s.pixmap, s.gc, 5, 40, b"\x05\x00quick\x05\x03brown")?;
            s.c.poly_text16(s.pixmap, s.gc, 5, 60, b"\x02\x00\x00\xe9\x00\xdf")?;
            s.set(&ChangeGCAux::new().function(GX::XOR))?;
            s.c.image_text8(s.pixmap, s.gc, 5, 80, b"xor")?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("windows", |s| {
            // Drawing on a window with others on it, and moving them.
            let color = |c| CreateWindowAux::new().background_pixel(c).border_pixel(0xffffff);
            let (a, b) = (s.c.generate_id()?, s.c.generate_id()?);
            s.c.create_window(0, a, s.window, 20, 20, 50, 40, 3, WindowClass::INPUT_OUTPUT, 0, &color(0xaa0000))?;
            s.c.create_window(0, b, s.window, 50, 40, 50, 40, 2, WindowClass::INPUT_OUTPUT, 0, &color(0x00aa00))?;
            s.c.map_subwindows(s.window)?;
            s.color(0xffff00)?;
            s.c.poly_line(CoordMode::ORIGIN, s.window, s.gc, &points(&[(0, 0), (159, 119)]))?;
            s.c.poly_line(CoordMode::ORIGIN, a, s.gc, &points(&[(0, 0), (159, 119)]))?;
            s.c.configure_window(b, &ConfigureWindowAux::new().x(70).height(20).stack_mode(StackMode::BELOW))?;
            s.c.clear_area(false, a, 5, 5, 10, 10)?;
            s.set(&ChangeGCAux::new().subwindow_mode(SubwindowMode::INCLUDE_INFERIORS))?;
            s.c.copy_area(s.window, s.pixmap, s.gc, 0, 0, 0, 0, W, H)?;
            s.c.destroy_window(a)?;
            s.c.copy_area(s.window, s.pixmap, s.gc, 60, 20, 100, 80, 60, 40)?;
            s.c.destroy_window(b)?;
            Ok(())
        }),
    ),
    (
        1,
        0,
        ("operators", |s| {
            let t = s.target()?;
            let from = s.picture(s.pattern(32, 12, 25)?, s.argb, &aux())?;
            let to = s.pattern(32, 12, 25)?;
            for op in 0..14u8 {
                let (x, y) = (op as i16 % 7 * 20 + 5, op as i16 / 7 * 50 + 5);
                let p = s.c.generate_id()?;
                s.c.create_pixmap(32, p, s.root, 12, 25)?;
                let gc = s.c.generate_id()?;
                s.c.create_gc(gc, p, &CreateGCAux::new())?;
                // Another way around, so that all kinds of pixels meet.
                s.c.copy_area(to, p, gc, 0, 10, 0, 0, 12, 15)?;
                s.c.copy_area(to, p, gc, 0, 0, 0, 15, 12, 10)?;
                let d = s.picture(p, s.argb, &aux())?;
                s.c.render_composite(PictOp::from(op), from, 0u32, d, 0, 0, 0, 0, 0, 0, 12, 25)?.check()?;
                s.c.render_composite(PictOp::SRC, d, 0u32, t, 0, 0, 0, 0, x, y, 12, 25)?;
            }
            Ok(())
        }),
    ),
    (
        1,
        0,
        ("masks", |s| {
            let t = s.target()?;
            let from = s.picture(s.pattern(32, 30, 30)?, s.argb, &aux().repeat(Repeat::NORMAL))?;
            let mask = s.picture(s.pattern(8, 30, 30)?, s.a8, &aux())?;
            s.c.render_composite(PictOp::OVER, from, mask, t, 3, 4, 0, 0, 5, 5, 50, 30)?;
            let mask = s.picture(s.pattern(32, 30, 30)?, s.argb, &aux().componentalpha(1).repeat(Repeat::REFLECT))?;
            s.c.render_composite(PictOp::OVER, from, mask, t, 0, 0, 2, 2, 60, 5, 50, 50)?;
            s.c.render_composite(
                PictOp::OVER,
                s.solid(0xffff, 0x8000, 0, 0xffff)?,
                mask,
                t,
                0,
                0,
                2,
                2,
                60,
                60,
                50,
                50,
            )?;
            Ok(())
        }),
    ),
    (
        2,
        30,
        ("transforms", |s| {
            let t = s.target()?;
            let f = |v: f64| (v * 65536.0) as i32;
            let pixmap = s.pattern(24, 20, 20)?;
            for (i, (filter, repeat)) in [
                ("nearest", Repeat::NONE),
                ("bilinear", Repeat::PAD),
                ("bilinear", Repeat::NORMAL),
                ("nearest", Repeat::REFLECT),
            ]
            .iter()
            .enumerate()
            {
                let from = s.picture(pixmap, s.rgb, &aux().repeat(*repeat))?;
                let m = render::Transform {
                    matrix11: f(0.45),
                    matrix12: f(0.2),
                    matrix13: f(-3.0),
                    matrix21: f(-0.2),
                    matrix22: f(0.45),
                    matrix23: f(4.0),
                    matrix31: 0,
                    matrix32: 0,
                    matrix33: f(1.0),
                };
                s.c.render_set_picture_transform(from, m)?;
                s.c.render_set_picture_filter(from, filter.as_bytes(), &[])?.check()?;
                s.c.render_composite(
                    PictOp::OVER,
                    from,
                    0u32,
                    t,
                    0,
                    0,
                    0,
                    0,
                    i as i16 % 2 * 80 + 2,
                    i as i16 / 2 * 60 + 2,
                    74,
                    54,
                )?;
            }
            Ok(())
        }),
    ),
    (
        3,
        40,
        ("gradients", |s| {
            let t = s.target()?;
            let color = |red, green, blue, alpha| render::Color { red, green, blue, alpha };
            let colors = [color(0xffff, 0, 0, 0xffff), color(0, 0xffff, 0, 0x8000), color(0, 0, 0xffff, 0xffff)];
            let stops = [0, 0x4000, 0x10000];
            for (i, repeat) in [Repeat::NONE, Repeat::NORMAL, Repeat::PAD].iter().enumerate() {
                let y = i as i16 * 40;
                let (a, b) = (s.c.generate_id()?, s.c.generate_id()?);
                s.c.render_create_linear_gradient(a, fix(10.0, 5.0), fix(50.0, 20.0), &stops, &colors)?.check()?;
                s.c.render_create_radial_gradient(b, fix(35.0, 18.0), fix(30.0, 20.0), 0, 20 << 16, &stops, &colors)?
                    .check()?;
                for (g, x) in [(a, 0), (b, 80)] {
                    s.c.render_change_picture(g, &render::ChangePictureAux::new().repeat(*repeat))?;
                    s.c.render_composite(PictOp::OVER, g, 0u32, t, 0, 0, 0, 0, x, y, 75, 38)?;
                }
            }
            Ok(())
        }),
    ),
    (
        2,
        0,
        ("trapezoids", |s| {
            let t = s.target()?;
            let from = s.solid(0xffff, 0xc000, 0, 0xc000)?;
            let line = |a, b, c, d| render::Linefix { p1: fix(a, b), p2: fix(c, d) };
            let traps = [
                render::Trapezoid {
                    top: fix(0.0, 5.3).y,
                    bottom: fix(0.0, 50.7).y,
                    left: line(20.5, 0.0, 5.0, 60.0),
                    right: line(40.0, 5.0, 70.3, 55.0),
                },
                render::Trapezoid {
                    top: fix(0.0, 30.0).y,
                    bottom: fix(0.0, 80.0).y,
                    left: line(50.0, 30.0, 50.0, 80.0),
                    right: line(60.4, 80.0, 60.4, 30.0),
                },
            ];
            s.c.render_trapezoids(PictOp::OVER, from, t, s.a8, 0, 0, &traps)?.check()?;
            let grad = s.picture(s.pattern(32, 30, 30)?, s.argb, &aux().repeat(Repeat::NORMAL))?;
            let tri = [render::Triangle { p1: fix(90.5, 10.0), p2: fix(150.0, 60.0), p3: fix(80.0, 100.5) }];
            s.c.render_triangles(PictOp::OVER, grad, t, s.a8, 0, 0, &tri)?.check()?;
            Ok(())
        }),
    ),
    (
        1,
        0,
        ("glyphs", |s| {
            let t = s.target()?;
            let set = s.c.generate_id()?;
            s.c.render_create_glyph_set(set, s.a8)?;
            let info = |w, h, x, y| render::Glyphinfo { width: w, height: h, x, y, x_off: w as i16 - 2, y_off: 1 };
            let data: Vec<u8> = (0..12 * 14 + 8 * 9u32).map(|i| (i * 29 % 256) as u8).collect();
            s.c.render_add_glyphs(set, &[1, 300], &[info(10, 14, 0, 12), info(8, 9, -2, 8)], &data)?.check()?;
            let from = s.solid(0xffff, 0xffff, 0xffff, 0xffff)?;
            let grad = s.picture(s.pattern(32, 30, 30)?, s.argb, &aux().repeat(Repeat::NORMAL))?;
            let text = |x: i16, y: i16| {
                let mut v = vec![3, 0, 0, 0];
                [x, y, 1, 300, 1, 0].iter().for_each(|n: &i16| v.extend(n.to_le_bytes()));
                v
            };
            s.c.render_composite_glyphs16(PictOp::OVER, from, t, 0u32, set, 0, 0, &text(10, 30))?.check()?;
            s.c.render_composite_glyphs16(
                PictOp::OVER,
                grad,
                t,
                s.a8,
                set,
                3,
                5,
                &[text(10, 60), text(5, 5)].concat(),
            )?
            .check()?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("second buffers", |s| {
            let (c, id) = (&s.c, || s.c.generate_id());
            let (w, inner, back, same, gc) = (id()?, id()?, id()?, id()?, id()?);
            let create = |id, inside, (x, y): (i16, i16), aux| {
                c.create_window(24, id, inside, x, y, 40, 30, 0, WindowClass::INPUT_OUTPUT, 0, &aux)
            };
            let tile = s.pattern(24, 7, 5)?;
            create(w, s.window, (10, 5), CreateWindowAux::new().background_pixmap(tile))?;
            create(inner, w, (25, 20), CreateWindowAux::new().background_pixel(0x00ff00))?;
            c.map_window(w)?;
            c.map_window(inner)?;
            c.dbe_query_version(1, 0)?.reply()?;
            c.dbe_allocate_back_buffer(w, back, 0)?.check()?;
            c.dbe_allocate_back_buffer(w, same, 0)?.check()?;
            c.create_gc(gc, w, &CreateGCAux::new().graphics_exposures(0))?;
            let draw = |on: u32, color: u32, r: Rectangle| -> Res {
                c.change_gc(gc, &ChangeGCAux::new().foreground(color))?;
                c.poly_fill_rectangle(on, gc, &[r])?;
                Ok(())
            };
            let aux = CreateGCAux::new().graphics_exposures(0).subwindow_mode(SubwindowMode::INCLUDE_INFERIORS);
            let all = id()?;
            c.create_gc(all, w, &aux)?;
            let ways = [SwapAction::BACKGROUND, SwapAction::COPIED, SwapAction::UNTOUCHED, SwapAction::UNTOUCHED];
            // The new pixels, and then what each way leaves.
            for (i, swap_action) in ways.into_iter().enumerate() {
                let x = i as i16;
                draw(if i % 2 == 0 { back } else { same }, 0xff0000 >> (i * 5), rect(x * 4, 0, 12, 40))?;
                draw(w, 0x8899aa, rect(0, x * 5, 30, 3))?;
                c.dbe_swap_buffers(&[SwapInfo { window: w, swap_action }])?.check()?;
                c.copy_area(w, s.pixmap, all, 0, 0, x * 40, 0, 40, 30)?;
                // Where the window inside is, a server that swaps for real has something else.
                c.copy_area(back, s.pixmap, all, 0, 0, x * 40, 30, 25, 20)?;
            }
            c.configure_window(w, &ConfigureWindowAux::new().width(50).height(20))?;
            draw(back, 0xffff00, rect(3, 3, 3, 3))?;
            c.dbe_swap_buffers(&[SwapInfo { window: w, swap_action: SwapAction::COPIED }])?.check()?;
            c.copy_area(w, s.pixmap, all, 0, 0, 0, 60, 25, 20)?;
            for (i, gravity) in [Gravity::NORTH_WEST, Gravity::CENTER, Gravity::SOUTH_EAST].into_iter().enumerate() {
                let i = i as u16;
                c.change_window_attributes(w, &ChangeWindowAttributesAux::new().bit_gravity(gravity))?;
                draw(back, 0xff, rect(20, 5, 7, 9))?;
                let (width, height) = (60 - i as u32 * 14, 30 + i as u32 * 6);
                c.configure_window(w, &ConfigureWindowAux::new().width(width).height(height))?;
                c.copy_area(back, s.pixmap, all, 0, 0, 30 + i as i16 * 40, 60, 40, 40)?;
            }
            c.destroy_window(w)?;
            Ok(())
        }),
    ),
    (
        0,
        0,
        ("shared files", |s| {
            let c = &s.c;
            c.shm_query_version()?.reply()?;
            let bytes: Vec<u8> = (0..40 * 30 * 4u32).map(|i| (i * 7 % 251) as u8).collect();
            let (file, segment) = (AppMemory::create(bytes.len() as u64)?, c.generate_id()?);
            file.write_bytes(0, &bytes).ok_or("can't write")?;
            c.shm_attach_fd(segment, file.as_fd().try_clone_to_owned()?, true)?.check()?;
            let z = ImageFormat::Z_PIXMAP.into();
            c.shm_put_image(s.pixmap, s.gc, 40, 30, 5, 5, 30, 20, 20, 10, 24, z, false, segment, 0)?.check()?;
            // Their own, with what is there now, and back to another place.
            let new = c.generate_id()?;
            let theirs = c.shm_create_segment(new, bytes.len() as u32, false)?.reply()?.shm_fd;
            c.shm_get_image(s.pixmap, 10, 5, 40, 30, !0, z, new, 0)?.reply()?;
            let data = AppMemory::new(theirs)?.read_bytes(0, bytes.len()).ok_or("can't read")?;
            c.put_image(ImageFormat::Z_PIXMAP, s.pixmap, s.gc, 40, 30, 90, 50, 0, 24, &data)?.check()?;
            for id in [segment, new] {
                c.shm_detach(id)?.check()?;
            }
            Ok(())
        }),
    ),
];

/// What a server says to a request: nothing, or the kind of error.
fn answer<T>(c: &RustConnection, result: Result<T, ReplyError>) -> Res<String> {
    match result {
        Ok(_) => Ok("fine".into()),
        Err(ReplyError::X11Error(e)) => Ok(match e.error_kind {
            // The numbers aren't the same on all servers.
            ErrorKind::Unknown(n) => {
                let first = |name| c.extension_information(name).ok().flatten().map(|i| (i.first_error, name));
                let of = ["SYNC", "XFIXES", "MIT-SHM", "DOUBLE-BUFFER"]
                    .into_iter()
                    .filter_map(first)
                    .filter(|f| f.0 <= n)
                    .max();
                of.map_or(format!("error {n}"), |(first, name)| format!("{name} error {}", n - first))
            }
            kind => format!("{kind:?}"),
        }),
        Err(e) => Err(e.into()),
    }
}

fn state(c: &RustConnection, alarm: u32) -> Res<String> {
    Ok(match c.sync_query_alarm(alarm)?.reply() {
        Ok(a) => {
            let t = a.trigger;
            format!("{:?} {:?} {:?} {:?} {}", t.wait_value, t.test_type, a.delta, a.state, a.events)
        }
        Err(_) => "there is none".into(),
    })
}

/// Most apps end at the first request that is refused, so we may refuse none
/// that others don't.
fn answers(s: &Screen) -> Res<Vec<(String, String)>> {
    let (c, w, none) = (&s.c, s.window, 0x1234);
    let mut all = vec![];
    macro_rules! ask {
        ($name:expr, $request:expr, $wait:ident) => {
            all.push(($name.to_string(), answer(c, $request?.$wait())?))
        };
    }
    c.randr_query_version(1, 5)?.reply()?;
    let resources = c.randr_get_screen_resources(w)?.reply()?;
    let (output, mode) = (resources.outputs[0], resources.modes[0].id);
    for (n, crtc) in [("", resources.crtcs[0]), (" of none", none)] {
        ask!(format!("transform{n}"), c.randr_get_crtc_transform(crtc), reply);
        ask!(format!("gamma{n}"), c.randr_get_crtc_gamma(crtc), reply);
        ask!(format!("panning{n}"), c.randr_get_panning(crtc), reply);
        let config = c.randr_set_crtc_config(crtc, 0u32, 0u32, 0, 0, mode, randr::Rotation::ROTATE0, &[output]);
        ask!(format!("set mode{n}"), config, reply);
    }
    ask!("primary", c.randr_set_output_primary(w, output), check);
    ask!("unknown property", c.randr_query_output_property(output, AtomEnum::CURSOR.into()), reply);
    ask!("destroy unknown mode", c.randr_destroy_mode(none), check);
    ask!("unknown provider", c.randr_get_provider_info(none, 0u32), reply);
    ask!("properties of unknown provider", c.randr_list_provider_properties(none), reply);
    ask!("size", c.randr_set_screen_config(w, 0u32, 0u32, 0, randr::Rotation::ROTATE0, 0), reply);

    ask!("select nothing", c.xinput_select_extension_event(w, &[]), check);
    ask!("selected", c.xinput_get_selected_extension_events(w), reply);
    ask!("don't propagate", c.xinput_get_device_dont_propagate_list(w), reply);
    // The masters, a mouse, a keyboard, and nothing.
    for d in [2, 3, 4, 5, 99] {
        let press = (d as u32) << 8 | 69;
        ask!(format!("open {d}"), c.xinput_open_device(d), reply);
        ask!(format!("select of {d}"), c.xinput_select_extension_event(w, &[press]), check);
        ask!(format!("keys of {d}"), c.xinput_get_device_key_mapping(d, 8, 4), reply);
        ask!(format!("modifiers of {d}"), c.xinput_get_device_modifier_mapping(d), reply);
        ask!(format!("buttons of {d}"), c.xinput_get_device_button_mapping(d), reply);
        ask!(format!("state of {d}"), c.xinput_query_device_state(d), reply);
        ask!(format!("focus of {d}"), c.xinput_get_device_focus(d), reply);
        ask!(format!("properties of {d}"), c.xinput_list_device_properties(d), reply);
        let property = c.xinput_get_device_property(AtomEnum::CURSOR.into(), 0, 0, 1, d, false);
        ask!(format!("a property of {d}"), property, reply);
        ask!(format!("make {d} the keyboard"), c.xinput_change_keyboard_device(d), reply);
        ask!(format!("ungrab {d}"), c.xinput_ungrab_device(0u32, d), check);
        let events = c.xinput_allow_device_events(0u32, xinput::DeviceInputMode::ASYNC_ALL, d);
        ask!(format!("allow events of {d}"), events, check);
        ask!(format!("close {d}"), c.xinput_close_device(d), check);
    }

    let (root, visual) = (&c.setup().roots[0], c.setup().roots[0].root_visual);
    ask!("clients", c.res_query_clients(), reply);
    let spec = res::ClientIdSpec { client: w, mask: res::ClientIdMask::LOCAL_CLIENT_PID };
    let ids = c.res_query_client_ids(&[spec])?.reply()?.ids;
    let found = ids.iter().map(|i| i.value.clone()).collect::<Vec<_>>() == [[std::process::id()]];
    all.push(("process of a window".into(), format!("found: {found}")));
    for (n, id) in [("", w), (" of nobody", 0x7f00_0000)] {
        ask!(format!("resources{n}"), c.res_query_client_resources(id), reply);
        ask!(format!("pixmap bytes{n}"), c.res_query_client_pixmap_bytes(id), reply);
        ask!(format!("resource bytes{n}"), c.res_query_resource_bytes(id, &[]), reply);
        let any = [res::ResourceIdSpec { resource: 0, type_: 0 }];
        ask!(format!("bytes of any resource{n}"), c.res_query_resource_bytes(id, &any), reply);
    }

    ask!("GLX version", c.glx_query_version(1, 4), reply);
    for (n, screen) in [("", 0), (" of no screen", 9)] {
        ask!(format!("GLX visuals{n}"), c.glx_get_visual_configs(screen), reply);
        ask!(format!("GLX configs{n}"), c.glx_get_fb_configs(screen), reply);
        ask!(format!("GLX name{n}"), c.glx_query_server_string(screen, 1), reply);
    }
    // The first kind of surface with the visual that all windows have.
    let list = c.glx_get_fb_configs(0)?.reply()?;
    let length = list.num_properties as usize * 2;
    let value = |v: &[u32], key: u32| v.chunks_exact(2).find(|p| p[0] == key).map(|p| p[1]);
    let config = list.property_list.chunks_exact(length).find(|v| value(v, 0x800b) == Some(visual));
    let config = config.and_then(|v| value(v, 0x8013)).ok_or("no GLX config for windows")?;
    let id = || c.generate_id();
    let (old, new, newest) = (id()?, id()?, id()?);
    ask!("GLX context", c.glx_create_context(old, visual, 0, 0, true), check);
    ask!("GLX context of no visual", c.glx_create_context(id()?, none, 0, 0, true), check);
    ask!("GLX context that shares with none", c.glx_create_context(id()?, visual, 0, none, true), check);
    ask!("GLX context again", c.glx_create_context(old, visual, 0, 0, true), check);
    ask!("new GLX context", c.glx_create_new_context(new, config, 0, 0x8014, old, true), check);
    ask!("new GLX context of no config", c.glx_create_new_context(id()?, none, 0, 0x8014, 0, true), check);
    let version = |major, minor| [0x2091, major, 0x2092, minor];
    ask!("GLX context 2.1", c.glx_create_context_attribs_arb(newest, config, 0, 0, true, &version(2, 1)), check);
    for (major, minor) in [(1, 6), (2, 2), (3, 4), (9, 0)] {
        let context = c.glx_create_context_attribs_arb(id()?, config, 0, 0, true, &version(major, minor));
        ask!(format!("GLX context {major}.{minor}"), context, check);
    }
    let profile = c.glx_create_context_attribs_arb(id()?, config, 0, 0, true, &[0x9126, 64]);
    ask!("GLX context of no profile", profile, check);
    for (n, context) in [("", old), (" of none", none)] {
        ask!(format!("GLX context direct{n}"), c.glx_is_direct(context), reply);
        ask!(format!("GLX context asked{n}"), c.glx_query_context(context), reply);
    }
    let (window, pixmap, buffer) = (id()?, id()?, id()?);
    let plain = id()?;
    c.create_window(0, plain, root.root, 0, 0, 9, 9, 0, WindowClass::INPUT_OUTPUT, visual, &Default::default())?;
    ask!("GLX window", c.glx_create_window(0, config, plain, window, &[]), check);
    ask!("GLX window of none", c.glx_create_window(0, config, none, id()?, &[]), check);
    ask!("GLX pixmap", c.glx_create_pixmap(0, config, s.pixmap, pixmap, &[]), check);
    ask!("GLX pixmap of none", c.glx_create_pixmap(0, config, none, id()?, &[]), check);
    ask!("GLX buffer", c.glx_create_pbuffer(0, config, buffer, &[0x8041, 9, 0x8040, 9]), check);
    for (n, d) in [("window", window), ("pixmap", pixmap), ("buffer", buffer), ("nothing", none)] {
        ask!(format!("size of GLX {n}"), c.glx_get_drawable_attributes(d), reply);
    }
    for (n, d) in [("", window), (" again", window)] {
        ask!(format!("destroy GLX window{n}"), c.glx_delete_window(d), check);
    }
    for (n, d) in [("", pixmap), (" again", pixmap)] {
        ask!(format!("destroy GLX pixmap{n}"), c.glx_destroy_pixmap(d), check);
    }
    for (n, d) in [("", buffer), (" again", buffer)] {
        ask!(format!("destroy GLX buffer{n}"), c.glx_destroy_pbuffer(d), check);
    }
    for (n, d) in [("", old), (" again", old)] {
        ask!(format!("destroy GLX context{n}"), c.glx_destroy_context(d), check);
    }

    ask!("SYNC version", c.sync_initialize(3, 1), reply);
    let wide = |v: i64| sync::Int64 { hi: (v >> 32) as i32, lo: v as u32 };
    let (counter, alarm, fence) = (id()?, id()?, id()?);
    ask!("counter", c.sync_create_counter(counter, wide(5)), check);
    ask!("counter again", c.sync_create_counter(counter, wide(5)), check);
    ask!("count", c.sync_change_counter(counter, wide(-12)), check);
    ask!("count too far", c.sync_change_counter(counter, wide(i64::MIN)), check);
    for (n, d) in [("", counter), (" of none", none)] {
        ask!(format!("value{n}"), c.sync_query_counter(d), reply);
        ask!(format!("set value{n}"), c.sync_set_counter(d, wide(3)), check);
    }
    let base = sync::CreateAlarmAux::new;
    let kinds = [
        ("plain", base()),
        ("on a counter", base().counter(counter)),
        ("on none", base().counter(none)),
        ("later", base().counter(counter).value(wide(9))),
        ("from there", base().counter(counter).value_type(sync::VALUETYPE::RELATIVE).value(wide(9))),
        ("backwards", base().counter(counter).delta(wide(-1))),
        ("downwards", base().counter(counter).test_type(sync::TESTTYPE::NEGATIVE_COMPARISON).delta(wide(-4))),
        ("downwards by default", base().counter(counter).test_type(sync::TESTTYPE::NEGATIVE_TRANSITION)),
        ("only once", base().counter(counter).delta(wide(0))),
        ("only once when it changes", {
            base().counter(counter).delta(wide(0)).test_type(sync::TESTTYPE::POSITIVE_TRANSITION)
        }),
        ("silent", base().counter(counter).events(0)),
    ];
    for (n, aux) in kinds {
        let new = id()?;
        ask!(format!("alarm {n}"), c.sync_create_alarm(new, &aux), check);
        for value in [4, 9, 30, -7] {
            ask!(format!("set {value} with alarm {n}"), c.sync_set_counter(counter, wide(value)), check);
            all.push((format!("alarm {n} at {value}"), state(c, new)?));
        }
        ask!(format!("destroy alarm {n}"), c.sync_destroy_alarm(new), check);
    }
    ask!("last alarm", c.sync_create_alarm(alarm, &base().counter(counter).value(wide(99))), check);
    ask!("change it", c.sync_change_alarm(alarm, &sync::ChangeAlarmAux::new().value(wide(50))), check);
    all.push(("changed alarm".into(), state(c, alarm)?));
    ask!("change alarm of none", c.sync_change_alarm(none, &Default::default()), check);
    ask!("destroy alarm of none", c.sync_destroy_alarm(none), check);
    ask!("wait for nothing", c.sync_await_(&[]), check);
    for (n, d) in [("", counter), (" again", counter)] {
        ask!(format!("destroy counter{n}"), c.sync_destroy_counter(d), check);
    }
    all.push(("alarm without its counter".into(), state(c, alarm)?));
    ask!("fence", c.sync_create_fence(w, fence, false), check);
    ask!("fence of none", c.sync_create_fence(none, id()?, false), check);
    for (n, d) in [("", fence), (" of none", none)] {
        ask!(format!("reset fence{n}"), c.sync_reset_fence(d), check);
        ask!(format!("trigger fence{n}"), c.sync_trigger_fence(d), check);
        ask!(format!("fence state{n}"), c.sync_query_fence(d), reply);
        ask!(format!("wait for fence{n}"), c.sync_await_fence(&[d]), check);
    }
    ask!("wait for no fence", c.sync_await_fence(&[]), check);

    ask!("shared memory", c.shm_query_version(), reply);
    let (memory, small, other) = (AppMemory::create(100)?, id()?, id()?);
    ask!("attach a file", c.shm_attach_fd(small, memory.as_fd().try_clone_to_owned()?, true), check);
    let image = |segment: u32, offset: u32| {
        let z = ImageFormat::Z_PIXMAP.into();
        c.shm_put_image(s.pixmap, s.gc, 5, 5, 0, 0, 5, 5, 0, 0, 24, z, false, segment, offset)
    };
    ask!("image that fits", image(small, 0), check);
    ask!("image that doesn't", image(small, 4), check);
    ask!("image of none", image(none, 0), check);
    let get = |segment| c.shm_get_image(s.pixmap, 0, 0, 5, 5, !0, ImageFormat::Z_PIXMAP.into(), segment, 0);
    ask!("read into what is read only", get(small), reply);
    ask!("new segment", c.shm_create_segment(other, 100, false), reply);
    ask!("new segment again", c.shm_create_segment(other, 100, false), reply);
    ask!("read into it", get(other), reply);
    for (n, d) in [("", small), (" again", small)] {
        ask!(format!("detach a file{n}"), c.shm_detach(d), check);
    }

    ask!("XFIXES version", c.xfixes_query_version(6, 0), reply);
    let terminate = xfixes::ClientDisconnectFlags::TERMINATE;
    ask!("disconnect mode", c.xfixes_set_client_disconnect_mode(terminate), check);
    let mode = c.xfixes_get_client_disconnect_mode()?.reply()?.disconnect_mode;
    all.push(("asked disconnect mode".into(), format!("{mode:?}")));
    let formats = c.render_query_pict_formats()?.reply()?.formats;
    ask!("colors by number", c.render_query_pict_index_values(formats[0].id), reply);

    let swap = |window: u32, action: u8| SwapInfo { window, swap_action: SwapAction::from(action) };
    let (back, input) = (id()?, id()?);
    c.create_window(0, input, w, 0, 0, 9, 9, 0, WindowClass::INPUT_ONLY, 0, &Default::default())?;
    ask!("buffers version", c.dbe_query_version(1, 0), reply);
    ask!("swap without a buffer", c.dbe_swap_buffers(&[swap(w, 0)]), check);
    ask!("swap none", c.dbe_swap_buffers(&[swap(none, 0)]), check);
    ask!("swap nothing", c.dbe_swap_buffers(&[]), check);
    ask!("buffer", c.dbe_allocate_back_buffer(w, back, 0), check);
    ask!("buffer again", c.dbe_allocate_back_buffer(w, back, 0), check);
    ask!("buffer of none", c.dbe_allocate_back_buffer(none, id()?, 0), check);
    ask!("buffer without pixels", c.dbe_allocate_back_buffer(input, id()?, 0), check);
    ask!("buffer for an odd way", c.dbe_allocate_back_buffer(w, id()?, 9), check);
    ask!("swap", c.dbe_swap_buffers(&[swap(w, 1)]), check);
    ask!("swap in an odd way", c.dbe_swap_buffers(&[swap(w, 4)]), check);
    ask!("swap twice", c.dbe_swap_buffers(&[swap(w, 1), swap(w, 1)]), check);
    ask!("size of a buffer", c.get_geometry(back), reply);
    ask!("begin", c.dbe_begin_idiom(), check);
    ask!("end", c.dbe_end_idiom(), check);
    for (n, d) in [("", back), (" of none", none)] {
        let window = c.dbe_get_back_buffer_attributes(d)?.reply()?.attributes.window;
        all.push((format!("window of a buffer{n}"), format!("same: {}, none: {}", window == w, window == 0)));
    }
    ask!("visuals for buffers", c.dbe_get_visual_info(&[]), reply);
    ask!("visuals for buffers of a window", c.dbe_get_visual_info(&[w]), reply);
    ask!("visuals for buffers of none", c.dbe_get_visual_info(&[none]), reply);
    for (n, d) in [("", back), (" again", back)] {
        ask!(format!("no more buffer{n}"), c.dbe_deallocate_back_buffer(d), check);
    }

    // Not asking to tell windows, since that can crash X.org's.
    ask!("Present version", c.present_query_version(1, 2), reply);
    let select = |id: u32, window: u32, mask: u32| c.present_select_input(id, window, mask.into());
    let (events, small) = (id()?, id()?);
    c.create_pixmap(8, small, w, 9, 9)?.check()?;
    ask!("no picture events", select(id()?, w, 0), check);
    ask!("picture events", select(events, w, 7), check);
    ask!("picture events again", select(events, w, 2), check);
    ask!("picture events elsewhere", select(events, plain, 2), check);
    ask!("picture events of none", select(id()?, none, 2), check);
    ask!("odd picture events", select(id()?, w, 99), check);
    ask!("tell the time", c.present_notify_msc(w, 1, 0, 0, 0), check);
    ask!("tell the time of none", c.present_notify_msc(none, 1, 0, 0, 0), check);
    ask!("tell an odd time", c.present_notify_msc(w, 1, 0, 3, 3), check);
    let show = |window, pixmap, (update, wait, idle), options, (divisor, remainder), n: &[u32]| {
        let n: Vec<_> = n.iter().map(|window| present::Notify { window: *window, serial: 1 }).collect();
        c.present_pixmap(window, pixmap, 1, 0, update, 0, 0, 0, wait, idle, options, 0, divisor, remainder, &n)
    };
    ask!("present", show(plain, s.pixmap, (0, 0, 0), 0, (0, 0), &[]), check);
    ask!("present with fence", show(plain, s.pixmap, (0, fence, fence), 1, (4, 1), &[]), check);
    ask!("present on none", show(none, s.pixmap, (0, 0, 0), 0, (0, 0), &[]), check);
    ask!("present none", show(plain, none, (0, 0, 0), 0, (0, 0), &[]), check);
    ask!("present another depth", show(plain, small, (0, 0, 0), 0, (0, 0), &[]), check);
    ask!("present part of none", show(plain, s.pixmap, (none, 0, 0), 0, (0, 0), &[]), check);
    ask!("present after none", show(plain, s.pixmap, (0, none, 0), 0, (0, 0), &[]), check);
    ask!("present before none", show(plain, s.pixmap, (0, 0, none), 0, (0, 0), &[]), check);
    ask!("present in odd ways", show(plain, s.pixmap, (0, 0, 0), 1 << 9, (0, 0), &[]), check);
    ask!("present at an odd time", show(plain, s.pixmap, (0, 0, 0), 0, (3, 3), &[]), check);
    ask!("present at an unclear time", show(plain, s.pixmap, (0, 0, 0), 0, (0, 3), &[]), check);
    ask!("present and tell none", show(plain, s.pixmap, (0, 0, 0), 0, (0, 0), &[none]), check);
    for (n, d) in [("", fence), (" again", fence)] {
        ask!(format!("destroy fence{n}"), c.sync_destroy_fence(d), check);
    }
    Ok(all)
}

fn run() -> Res<bool> {
    let names: Vec<String> = std::env::args().skip(1).collect();
    let [a, b] = &names[..] else { return Err("usage: bw-compare-x11 :1 :2".into()) };
    let screens = [Screen::open(a)?, Screen::open(b)?];
    let mut good = true;
    for ((name, ours), (_, theirs)) in answers(&screens[0])?.into_iter().zip(answers(&screens[1])?) {
        let ok = ours == theirs;
        good &= ok;
        let more = if ok { String::new() } else { format!(", not {theirs}") };
        println!("{}  {name}: {ours}{more}", if ok { "ok   " } else { "FAIL " });
    }
    for (tolerance, allowed, (name, draw)) in TESTS {
        let mut images = vec![];
        for s in &screens {
            // All from the start again.
            s.c.free_gc(s.gc)?;
            s.c.create_gc(s.gc, s.pixmap, &CreateGCAux::new().foreground(0x203040).font(s.font).graphics_exposures(0))?;
            s.c.poly_fill_rectangle(s.pixmap, s.gc, &[rect(0, 0, W, H)])?;
            draw(s).map_err(|e| format!("{name}: {e}"))?;
            s.c.sync()?;
            while let Some(e) = s.c.poll_for_event()? {
                if let x11rb::protocol::Event::Error(e) = e {
                    return Err(format!("{name}: {e:?}").into());
                }
            }
            let image = s.c.get_image(ImageFormat::Z_PIXMAP, s.pixmap, 0, 0, W, H, u32::MAX)?.reply()?;
            images.push(image.data);
        }
        let mut differ = vec![];
        for (i, (p, q)) in images[0].chunks_exact(4).zip(images[1].chunks_exact(4)).enumerate() {
            let most = p[..3].iter().zip(&q[..3]).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            if most > *tolerance {
                differ.push((i % W as usize, i / W as usize, most));
            }
        }
        let ok = differ.len() <= *allowed;
        good &= ok;
        let first = differ.first().map(|d| format!(", first at {},{} by {}", d.0, d.1, d.2)).unwrap_or_default();
        println!("{}  {name}: {} pixels differ{first}", if ok { "ok   " } else { "FAIL " }, differ.len());
        if let Some(folder) = std::env::var_os("COMPARE_SAVE").filter(|_| !differ.is_empty()) {
            for (i, image) in images.iter().enumerate() {
                let path = std::path::Path::new(&folder).join(format!("{name}-{i}.ppm"));
                let rgb: Vec<u8> = image.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
                std::fs::write(path, [format!("P6 {W} {H} 255\n").into_bytes(), rgb].concat())?;
            }
        }
    }
    Ok(good)
}

fn main() {
    match run() {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}
