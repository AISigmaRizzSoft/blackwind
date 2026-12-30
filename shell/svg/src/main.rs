// SPDX-License-Identifier: MIT
//! Draws SVG pictures for `libbw_app.so`, which starts it for each one:
//!
//!     bw-svg WIDTH HEIGHT <PICTURE
//!
//! It writes the picture's own width and height, and then the pixels of its middle, enlarged or shrunk to cover this
//! size: red, green, blue and alpha, premultiplied. With 0 0 there are no pixels. Numbers are 32 bits, little endian.
//!
//! SVG is almost a programming language, and files can come from anyone. So this is a program of its own that can't
//! open files, use the network or start anything, and has only so much memory and time. The system's fonts are in its
//! memory before it gives up those rights, and it looks at the picture only afterwards.
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::fontdb::{Database, Family, Source};
use resvg::usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree};
use std::collections::BTreeMap;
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
    let mut text = String::new();
    std::io::stdin().take(MAX_FILE).read_to_string(&mut text).map_err(|e| e.to_string())?;
    // Fonts take a moment, and most pictures have no text. Pictures in the file may have some.
    let needs_fonts = text.contains("text") || text.contains("image/svg");
    let (fonts, size) = if needs_fonts { fonts() } else { (Database::new(), 0) };
    bwos::confine(MEMORY + size, SECONDS).map_err(|e| format!("can't confine itself: {e}"))?;
    // A few of them can stand for more than all memory.
    if text.contains(ENTITY) {
        return Err("it defines entities".into());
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
    let fonts = FontdbResolver::new(move || fonts);
    let resolvers = Resolvers { image_href, font: &fonts };
    let tree = Tree::from_str(&text, &Options::default(), &resolvers).map_err(|e| e.to_string())?;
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

/// All fonts of the system, or those in the folder `KNIGHT_FONTS`, and how large their files are.
fn fonts() -> (Database, u64) {
    let mut db = Database::new();
    match std::env::var_os("KNIGHT_FONTS") {
        Some(folder) => db.load_fonts_dir(folder),
        None => db.load_system_fonts(),
    }
    let mut files = BTreeMap::new();
    for id in db.faces().map(|f| f.id).collect::<Vec<_>>() {
        // SAFETY: if someone changes the file in this moment, only this program ends.
        unsafe { db.make_shared_face_data(id) };
        match db.face_source(id) {
            Some((Source::SharedFile(path, data), _)) => {
                files.insert(path, (*data).as_ref().len() as u64);
            }
            // It can't be opened later.
            _ => db.remove_face(id),
        }
    }
    // Without a font by these names there would be no text at all.
    let exists = |name: &str| db.faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)));
    let any = db.faces().next().and_then(|f| f.families.first()).map(|f| f.0.clone()).unwrap_or_default();
    let or = |family: Family, others: [&str; 3]| {
        let own = db.family_name(&family);
        std::iter::once(own).chain(others).find(|n| exists(n)).unwrap_or(&any).to_string()
    };
    let sans = or(Family::SansSerif, ["Noto Sans", "DejaVu Sans", "Liberation Sans"]);
    let serif = or(Family::Serif, ["Noto Serif", "DejaVu Serif", &sans]);
    let mono = or(Family::Monospace, ["Noto Sans Mono", "DejaVu Sans Mono", &sans]);
    let cursive = or(Family::Cursive, [&sans; 3]);
    let fantasy = or(Family::Fantasy, [&sans; 3]);
    db.set_sans_serif_family(sans);
    db.set_serif_family(serif);
    db.set_monospace_family(mono);
    db.set_cursive_family(cursive);
    db.set_fantasy_family(fantasy);
    (db, files.values().sum())
}
