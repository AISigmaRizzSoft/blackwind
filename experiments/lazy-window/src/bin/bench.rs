// SPDX-License-Identifier: MIT
//! Compares lazy drawing with ordinary buffers.
use lazy_window::{compositor::Window, engine::Engine, format::*};
use std::time::Instant;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn pss_kb(pid: &str) -> Res<f64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))?;
    Ok(s.lines().find_map(|l| l.strip_prefix("Pss:")).ok_or("Pss")?.trim().trim_end_matches(" kB").parse()?)
}

fn median(mut v: Vec<f64>) -> f64 { v.sort_by(f64::total_cmp); v[v.len() / 2] }

fn main() -> Res<()> {
    let app = std::env::current_exe()?.with_file_name("app");
    if let Some(mode) = std::env::args().nth(1) {
        // One measurement in a fresh process, so memory numbers are clean.
        let size: Vec<usize> = std::env::args().skip(2).map(|a| a.parse()).collect::<Result<_, _>>()?;
        let (w, h) = (size[0], size[1]);
        let mut win = Window::open(&app, &mode, (w, h))?;
        // Three more windows, each past its first frame, for the memory number.
        let mut others = Vec::new();
        for _ in 0..3 {
            let mut o = Window::open(&app, &mode, (w, h))?;
            o.resize(w, h)?;
            others.push(o);
        }
        let mut time = |n: usize, f: &mut dyn FnMut(&mut Window, usize) -> Res<()>| -> Res<f64> {
            let mut t = Vec::new();
            for i in 0..n {
                let start = Instant::now();
                f(&mut win, i)?;
                t.push(start.elapsed().as_secs_f64() * 1e3);
            }
            Ok(median(t))
        };
        let resize = time(24, &mut |win, i| win.resize(w - 48 + i * 2, h - 24 + i))?;
        time(2, &mut |win, _| win.resize(w, h))?;
        let redraw = time(24, &mut |win, _| { win.redraw(); Ok(()) })?;
        let click = time(12, &mut |win, _| win.click(w as u32 - 60, 35))?;
        let busy = time(3, &mut |win, i| {
            win.stall(100)?;
            win.resize(w - i - 1, h)
        })?;
        // Let the app finish its last sleep before reading its memory.
        std::thread::sleep(std::time::Duration::from_millis(350));
        let mut memory = pss_kb("self")?;
        for w in others.iter().chain([&win]) { memory += pss_kb(&w.child.id().to_string())?; }
        let memory = memory / 1024.0;
        println!("{resize} {busy} {click} {redraw} {memory} {}", win.scene_bytes());
        return Ok(());
    }
    println!("{:22}{:>14}{:>14}{:>14}{:>14}{:>14}{:>12}", "", "resize ms", "app busy ms", "click ms", "redraw ms", "4 windows MiB", "scene bytes");
    for (w, h) in [("800", "600"), ("1920", "1080"), ("3840", "2160")] {
        let mut runs = [vec![], vec![]];
        for round in 0..3 {
            for i in 0..2 {
                let mode = (i + round) % 2; // alternate so drift hits both
                let out = std::process::Command::new(std::env::current_exe()?).args([["buffer", "lazy"][mode], w, h]).output()?;
                if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).into()); }
                let row: Vec<f64> = String::from_utf8(out.stdout)?.split_whitespace().map(|v| v.parse()).collect::<Result<_, _>>()?;
                runs[mode].push(row);
            }
        }
        for (mode, name) in ["buffer", "lazy"].iter().enumerate() {
            let m: Vec<f64> = (0..6).map(|c| median(runs[mode].iter().map(|r| r[c]).collect())).collect();
            println!("{:22}{:14.2}{:14.2}{:14.2}{:14.2}{:14.1}{:12}", format!("{w}x{h} {name}"), m[0], m[1], m[2], m[3], m[4], m[5]);
        }
    }

    // The costliest scenes found that still pass every limit.
    let mut engine = Engine::new(&std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")?)?;
    let (w, h) = (1920, 1080);
    let mut screen = vec![0; w * h];
    let mut fills = Builder::default();
    for _ in 0..8 { fills.open(Node { color: 0x80ffffff, radius: 255, grow: 1, ..Node::new(Kind::Column) }); }
    for _ in 0..8 { fills.close(); }
    let mut text = Builder::default();
    text.open(Node::new(Kind::Column));
    for i in 0..40 {
        let s: String = (0..2100).map(|c| char::from_u32(0x100 + (i * 97 + c) % 0x500).unwrap()).collect();
        text.leaf(Node { text: s, ..Node::new(Kind::Label) });
    }
    text.close();
    for (name, b) in [("fills", fills), ("text", text)] {
        let nodes = parse(&encode(&b.finish(), VERSION), 0)?;
        let start = Instant::now();
        let layout = engine.layout(&nodes, w, h)?;
        engine.draw(&nodes, &layout, &[], &mut screen, w);
        println!("hostile {name} at {w}x{h}: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
    }
    Ok(())
}
