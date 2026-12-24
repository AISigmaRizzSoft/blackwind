// SPDX-License-Identifier: MIT
//! A window with a button. Every click adds a square. Used by test scenarios.
//!
//!     bw-test-window [TITLE] [COLOR]
use bw_native::{Display, Event};
use bwbus::{until_session_ends, Bus};

const W: u32 = 240;
const H: u32 = 140;
const BUTTON: [i32; 4] = [40, 80, 160, 36]; // x, y, w, h

fn picture(color: u32, clicks: u32, pressed: bool) -> Vec<u32> {
    let mut p = vec![color; (W * H) as usize];
    let mut fill = |[x, y, w, h]: [i32; 4], c: u32| {
        for y in y..y + h {
            p[(y * W as i32 + x) as usize..][..w as usize].fill(c);
        }
    };
    fill(BUTTON, if pressed { 0x5b3fd6 } else { 0x7c5cff });
    for i in 0..clicks.min(10) as i32 {
        fill([20 + i * 20, 30, 12, 12], 0xf4f2ff);
    }
    p
}

fn main() -> std::io::Result<()> {
    until_session_ends(run())
}

fn run() -> std::io::Result<()> {
    let title = std::env::args().nth(1).unwrap_or("Test window".into());
    let color = std::env::args().nth(2).and_then(|c| u32::from_str_radix(&c, 16).ok()).unwrap_or(0x2f2748);
    let mut bus = Bus::connect()?;
    let mut display = Display::open(&mut bus)?;
    let window = display.create(&title, W, H)?;
    let (mut clicks, mut pressed) = (0, false);
    // First, so that windows of programs that wait for this one come later.
    let mut changed = !display.draw(window, &picture(color, clicks, pressed))?;
    bus.ready()?;
    loop {
        while let Some(e) = display.next_event()? {
            match e {
                Event::Button { button: 1, pressed: down, x, y, .. } => {
                    let [bx, by, bw, bh] = BUTTON;
                    let over = (bx..bx + bw).contains(&x) && (by..by + bh).contains(&y);
                    clicks += (pressed && !down && over) as u32;
                    pressed = down && over;
                    changed = true;
                }
                // Backspace starts over.
                Event::Key { code: 14, pressed: true, .. } => (clicks, changed) = (0, true),
                Event::Close { .. } => return display.destroy(window),
                _ => {}
            }
        }
        if changed && display.draw(window, &picture(color, clicks, pressed))? {
            changed = false;
        }
        while let Some(call) = bus.next_call()? {
            bus.reply(&call, Err("no methods here".into()))?;
        }
        display.wait(&bus)?;
    }
}
