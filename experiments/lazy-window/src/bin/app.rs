// SPDX-License-Identifier: MIT
//! The app side. Mode is `lazy`, `buffer`, or a misbehaving variant for tests.
use lazy_window::{engine::*, format::*, sys::*, *};
use std::fs::File;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// A mail-like window. Returns the scene and the index of its button.
fn ui(clicks: u32) -> (Vec<Node>, usize) {
    let mut b = Builder::default();
    let node = |kind, text: &str| Node { text: text.into(), ..Node::new(kind) };
    b.open(Node { color: 0xff1b1828, ..Node::new(Kind::Row) });
    b.open(Node { color: 0xff241f38, pad: 12, gap: 6, min: (200, 0), ..Node::new(Kind::Column) });
    for i in 0..20 {
        b.leaf(Node { color: if i == 2 { 0xff4b3a9a } else { 0 }, radius: 6, pad: 6, ..node(Kind::Label, &format!("Conversation {}", i + 1)) });
    }
    b.close();
    b.open(Node { pad: 20, gap: 14, grow: 1, ..Node::new(Kind::Column) });
    b.open(Node { gap: 14, ..Node::new(Kind::Row) });
    b.leaf(Node { grow: 1, ..node(Kind::Label, &format!("Replied {clicks} times")) });
    let button = b.leaf(Node { color: 0xff7c5cff, radius: 8, pad: 8, center: true, min: (120, 0), ..node(Kind::Button, "Reply") });
    b.close();
    b.leaf(Node { image: (320, 180), ..Node::new(Kind::Image) });
    b.open(Node { color: 0xff241f38, radius: 10, pad: 16, gap: 8, grow: 1, ..Node::new(Kind::Column) });
    for i in 0..14 {
        b.leaf(node(Kind::Label, &format!("{}. The compositor lays this text out without asking the app.", i + 1)));
    }
    b.close();
    b.close();
    b.close();
    (b.finish(), button)
}

fn main() -> Res<()> {
    let mode = std::env::args().nth(1).ok_or("mode")?;
    let conn = Conn(std::os::fd::AsFd::as_fd(&std::io::stdin()).try_clone_to_owned()?);
    let path = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
    let mut engine = Engine::new(&std::fs::read(path)?)?;

    // Stands in for video or custom drawing, which no layout can describe.
    let image_file = memfd()?;
    image_file.set_len(320 * 180 * 4)?;
    let mut image = Map::new(&image_file, 320 * 180 * 4, true)?;
    for (i, p) in image.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (i as u32 % 320, i as u32 / 320);
        *p = (x * 255 / 320) << 16 | (y * 255 / 180) << 8 | if (x / 20 + y / 20) % 2 == 0 { 200 } else { 120 };
    }
    if mode != "unsealed" { seal(&image_file, FIXED)?; }

    let mut lazy = mode != "buffer";
    let mut buffers: Option<[Map; 2]> = None;
    let (mut clicks, mut back) = (0, 0);
    let (mut started, mut font_sent) = (false, false);
    // Ends when the compositor closes the connection.
    while let Ok((msg, _)) = conn.recv() {
        let (nodes, button) = ui(clicks);
        let (mut w, mut h) = (msg[1] as usize, msg[2] as usize);
        match msg[0] {
            STALL => { std::thread::sleep(std::time::Duration::from_millis(msg[1] as u64)); continue; }
            CLICK => {
                // Lay out at the size the user saw, which the app may not know yet.
                (w, h) = (msg[3] as usize, msg[4] as usize);
                if hit(&nodes, &engine.layout(&nodes, w, h)?, msg[1] as i64, msg[2] as i64) == Some(button) { clicks += 1; }
            }
            REFUSED => lazy = false,
            RESIZE if lazy && started => continue,
            _ => {}
        }
        started = true;
        let nodes = ui(clicks).0;
        if lazy {
            let bytes = encode(&nodes, if mode == "future" { VERSION + 1 } else { VERSION });
            let scene = frozen(&bytes)?;
            if font_sent {
                conn.send(SCENE, &[], &[&scene, &image_file])?;
            } else {
                conn.send(SCENE, &[], &[&scene, &image_file, &File::open(path)?])?;
            }
            font_sent = true;
            continue;
        }
        if buffers.is_none() {
            // Best case for buffers: allocated once at full size, never reallocated.
            let files = [memfd()?, memfd()?];
            for f in &files { f.set_len(BUFFER_BYTES as u64)?; seal(f, FIXED)?; }
            conn.send(BUFFERS, &[], &[&files[0], &files[1]])?;
            buffers = Some([Map::new(&files[0], BUFFER_BYTES, true)?, Map::new(&files[1], BUFFER_BYTES, true)?]);
        }
        let layout = engine.layout(&nodes, w, h)?;
        let target = &mut buffers.as_mut().unwrap()[back].pixels_mut()[..w * h];
        engine.draw(&nodes, &layout, image.pixels(), target, w);
        conn.send(FRAME, &[back as u32, w as u32, h as u32], &[])?;
        back ^= 1;
    }
    Ok(())
}
