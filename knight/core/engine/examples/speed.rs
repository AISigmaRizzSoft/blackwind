// SPDX-License-Identifier: MIT
//! How long the engine takes. Run with --release.
use knight_engine::*;
use std::time::Instant;

fn main() {
    let time = |name: &str, n: u32, f: &mut dyn FnMut()| {
        let start = Instant::now();
        (0..n).for_each(|_| f());
        println!("{name:<32} {:8.2} ms", start.elapsed().as_secs_f64() * 1000.0 / n as f64);
    };
    let mut fonts = None;
    time("find installed fonts", 1, &mut || fonts = Fonts::installed());
    let mut ui = Ui::new(fonts.expect("no fonts"), "Speed");
    let mut last = None;
    for i in 0..20 {
        let row = ui.row(8.0);
        let entry = ui.entry(&format!("Text {i}"), "");
        for w in [ui.text("Name"), ui.button("Button"), ui.switch(i % 2 == 0), entry] {
            ui.add(row, w);
        }
        ui.add(ui.root(), row);
        last = Some(entry);
    }
    let (w, h) = (1920, 1080);
    let mut pixels = vec![0; w * h];
    let mut draw = |ui: &mut Ui| {
        ui.layout(w as f32, h as f32);
        ui.paint(&mut pixels, w, 1.0);
    };
    time("first frame, 1920x1080", 1, &mut || draw(&mut ui));
    ui.focus(last);
    time("type a letter and draw", 30, &mut || {
        ui.event(Event::Text("x".into()));
        draw(&mut ui);
    });
    let mut wide = false;
    time("resize without drawing", 30, &mut || {
        wide = !wide;
        ui.layout(if wide { 1000.0 } else { 1200.0 }, 800.0);
    });
    time("change the theme without drawing", 30, &mut || {
        ui.set_css(Origin::Theme, "@define-color accent red;");
        ui.layout(1000.0, 800.0);
    });
}
