// SPDX-License-Identifier: MIT
use lazy_window::{compositor::*, engine::*, format::*, sys::*};
use std::{fs::File, path::Path, time::Instant};

const APP: &str = env!("CARGO_BIN_EXE_app");
const FONT: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
fn open(mode: &str) -> Window { Window::open(Path::new(APP), mode, (900, 640)).unwrap() }

#[test]
fn both_ways_draw_the_same_pixels() {
    let (mut lazy, mut buffer) = (open("lazy"), open("buffer"));
    assert!(lazy.is_lazy() && !buffer.is_lazy());
    // Includes sizes too small for the content, where clipping matters.
    for (w, h) in [(900, 640), (1301, 777), (640, 480), (150, 90), (1, 1)] {
        lazy.resize(w, h).unwrap();
        buffer.resize(w, h).unwrap();
        assert!(lazy.screen == buffer.screen, "differs at {w}x{h}");
    }
}

#[test]
fn click_lands_after_a_resize_the_app_never_saw() {
    let mut w = open("lazy");
    w.resize(1200, 700).unwrap();
    let before = w.screen.clone();
    w.click(1200 - 60, 35).unwrap(); // the button moved here
    assert!(w.screen != before, "button did not react");
    let after = w.screen.clone();
    w.click(900 - 60, 35).unwrap(); // where it used to be
    assert!(w.screen == after, "reacted at the old position");
}

#[test]
fn falls_back_to_buffers() {
    let good = open("lazy");
    for (mode, why) in [("future", "unknown version"), ("unsealed", "file is not sealed")] {
        let w = open(mode);
        assert_eq!(w.refused.as_deref(), Some(why));
        assert!(!w.is_lazy() && w.screen == good.screen);
    }
}

fn column(kids: usize, kid: Node) -> Vec<Node> {
    let mut b = Builder::default();
    b.open(Node::new(Kind::Column));
    for _ in 0..kids { b.leaf(kid.clone()); }
    b.close();
    b.finish()
}

#[test]
fn refuses_expensive_scenes() {
    let text = |n| Node { text: "x".repeat(n), ..Node::new(Kind::Label) };
    assert_eq!(parse(&encode(&column(MAX_NODES, text(1)), VERSION), 0).err(), Some("bad node count"));
    assert_eq!(parse(&encode(&column(3, text(MAX_TEXT / 2)), VERSION), 0).err(), Some("too much text"));

    // 9,000 nodes that all point at the same 100 KB of text.
    let mut shared = encode(&column(9_000, text(0)), VERSION);
    shared[12..16].copy_from_slice(&100_000u32.to_le_bytes());
    for i in 1..=9_000 { shared[16 + i * 32 + 24..][..4].copy_from_slice(&100_000u32.to_le_bytes()); }
    shared.extend(vec![b'x'; 100_000]);
    assert_eq!(parse(&shared, 0).err(), Some("too much text"));

    let mut b = Builder::default();
    for _ in 0..100 { b.open(Node::new(Kind::Column)); }
    for _ in 0..100 { b.close(); }
    assert_eq!(parse(&encode(&b.finish(), VERSION), 0).err(), Some("too deep"));

    // Nested full-window fills.
    let mut b = Builder::default();
    for _ in 0..60 { b.open(Node { color: 0x80ffffff, grow: 1, ..Node::new(Kind::Column) }); }
    for _ in 0..60 { b.close(); }
    let nodes = parse(&encode(&b.finish(), VERSION), 0).unwrap();
    let engine = Engine::new(&std::fs::read(FONT).unwrap()).unwrap();
    assert_eq!(engine.layout(&nodes, 800, 600).err(), Some("too expensive to draw"));
}

/// Damage valid scenes at random. Nothing may panic or take long.
#[test]
fn survives_damaged_scenes() {
    std::thread::scope(|s| for seed in 1..=4 { s.spawn(move || damage(seed)); });
}

fn damage(seed: u64) {
    let mut engine = Engine::new(&std::fs::read(FONT).unwrap()).unwrap();
    let mut b = Builder::default();
    b.open(Node { pad: 4, gap: 3, color: 0xff112233, radius: 5, ..Node::new(Kind::Row) });
    for i in 0..6 {
        b.open(Node { grow: i, min: (20, 10), ..Node::new(Kind::Column) });
        b.leaf(Node { text: "héllo".into(), center: true, color: 0x80445566, radius: 9, ..Node::new(Kind::Button) });
        b.leaf(Node { image: (16, 16), ..Node::new(Kind::Image) });
        b.close();
    }
    b.close();
    let good = encode(&b.finish(), VERSION);
    let image = vec![0x123456u32; 32 * 32];
    let mut screen = vec![0u32; 200 * 150];
    let mut seed = seed * 0x9e3779b97f4a7c1;
    let mut random = move |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % n as u64) as usize };
    let (mut accepted, mut slowest) = (0, 0.0f64);
    for _ in 0..50_000 {
        let mut bytes = good.clone();
        for _ in 0..1 + random(4) {
            let i = random(bytes.len());
            bytes[i] = [0, 1, 0x7f, 0xff, random(256) as u8][random(5)];
        }
        if random(20) == 0 { bytes.truncate(random(bytes.len())); }
        let start = Instant::now();
        if let Ok(nodes) = parse(&bytes, image.len() * 4) {
            if let Ok(l) = engine.layout(&nodes, 200, 150) {
                engine.draw(&nodes, &l, &image, &mut screen, 200);
                accepted += 1;
            }
        }
        slowest = slowest.max(start.elapsed().as_secs_f64());
    }
    println!("{accepted} of 50000 damaged scenes were still valid and drawn; slowest {:.1} ms", slowest * 1e3);
    assert!(accepted > 1_000, "damage never reached the drawing code");
    assert!(slowest < 0.25);
}

#[test]
fn refuses_a_scene_that_could_change_after_checking() {
    use std::io::Write;
    let mut scene = memfd().unwrap();
    scene.write_all(&encode(&column(1, Node::new(Kind::Label)), VERSION)).unwrap();
    let image = memfd().unwrap();
    image.set_len(4096).unwrap();
    seal(&image, FIXED).unwrap();
    let r = Scene::accept(vec![scene, image, File::open(FONT).unwrap()], None, (100, 100));
    assert_eq!(r.err().unwrap().to_string(), "file is not sealed");
}
