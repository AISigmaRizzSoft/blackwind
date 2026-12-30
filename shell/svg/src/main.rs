// SPDX-License-Identifier: MIT
//! Draws SVG pictures for `libbw_app.so`, which starts it for each one:
//!
//!     bw-svg WIDTH HEIGHT <PICTURE
//!
//! It writes the picture's own width and height, and then the pixels of its middle, enlarged or shrunk to cover this
//! size: red, green, blue and alpha, premultiplied. With 0 0 there are no pixels. Numbers are 32 bits, little endian.
//!
//! SVG is almost a programming language, and files can come from anyone. So this is a program of its own that can't
//! open files, use the network or start anything, and has only so much memory and time. It draws no text, since fonts
//! are files too.
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{ImageHrefResolver, Options, Resolvers, Tree};
use std::io::{Read, Write};

const MAX_FILE: u64 = 64 << 20;
const MEMORY: u64 = 2 << 30;
const SECONDS: u64 = 10;
const ENTITY: &str = "<!ENTITY";

fn main() {
    if let Err(e) = run() {
        eprintln!("bw-svg: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let size: Vec<u32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let &[width, height] = &size[..] else { return Err("usage: bw-svg WIDTH HEIGHT <PICTURE".into()) };
    bwos::confine(MEMORY, SECONDS).map_err(|e| format!("can't confine itself: {e}"))?;
    let mut text = String::new();
    std::io::stdin().take(MAX_FILE).read_to_string(&mut text).map_err(|e| e.to_string())?;
    // A few of them can stand for more than all memory.
    if text.contains(ENTITY) {
        return Err("it defines entities".into());
    }
    if text.contains("<text") {
        eprintln!("bw-svg: its text isn't drawn. Programs can make outlines of it");
    }
    // Pictures in the file itself are fine. They can be SVG too.
    let own = ImageHrefResolver::default_data_resolver();
    let image_href = ImageHrefResolver {
        resolve_data: Box::new(move |kind, data, options, resolvers| {
            let is_fine = !data.windows(ENTITY.len()).any(|w| w == ENTITY.as_bytes());
            is_fine.then(|| own(kind, data, options, resolvers))?
        }),
        resolve_string: Box::new(|_, _, _| None),
    };
    let tree = Tree::from_str(&text, &Options::default(), &Resolvers { image_href }).map_err(|e| e.to_string())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let mut out = std::io::stdout();
    let mut write = |bytes: &[u8]| out.write_all(bytes).map_err(|e| e.to_string());
    write(&(w.ceil() as u32).to_le_bytes())?;
    write(&(h.ceil() as u32).to_le_bytes())?;
    if width == 0 || height == 0 {
        return Ok(());
    }
    let scale = (width as f32 / w).max(height as f32 / h);
    let (x, y) = ((width as f32 - w * scale) / 2.0, (height as f32 - h * scale) / 2.0);
    let mut pixels = Pixmap::new(width, height).ok_or("it is too large")?;
    resvg::render(&tree, Transform::from_row(scale, 0.0, 0.0, scale, x, y), &mut pixels.as_mut());
    write(pixels.data())
}
