// SPDX-License-Identifier: MIT
//! Shows the screen like bw-screen does with a graphics card, but nowhere. OpenGL
//! puts the scenes together, by the processor if there is nothing else. Whenever
//! nothing changes for a moment, the result has to be what the compositor draws
//! by itself. Every time it is, a line in target/scenes says so, or in the file
//! that the first argument names. Ends once all windows are gone. With `leave` as
//! the second argument, also when the pointer is in the corner.
use bwbus::{map, Bus, Value};
use bwos::paint::{Canvas, Painter};
use bwos::{wait, Access, Channel, SharedMemory, Wait};
use bwwm::output::{encode, next_whole, Input, Picture, Show};
use bwwm::scene::Composer;
use std::error::Error;
use std::io::Write;
use std::time::Duration;

type Res<T = ()> = Result<T, Box<dyn Error>>;

/// Drawing pictures over each other rounds differently.
fn differs(a: u32, b: u32) -> bool {
    (0..3).any(|i| (a >> (8 * i) & 0xff).abs_diff(b >> (8 * i) & 0xff) > 2)
}

fn compare(bus: &mut Bus, canvas: &Canvas) -> Res {
    let (_, mut handles) = bus.call("compositor", "screenshot", map([("pointer", Value::Bool(true))]), &[])?;
    let memory = SharedMemory::open(handles.remove(0), Access::ReadOnly)?;
    let mut wanted = vec![0; memory.words()];
    memory.copy_out(0, &mut wanted);
    let got = canvas.pixels();
    let wrong = got.iter().zip(&wanted).filter(|(a, b)| differs(**a, **b)).count();
    if got.len() != wanted.len() || wrong > 0 {
        return Err(format!("{wrong} pixels are wrong").into());
    }
    Ok(())
}

fn run() -> Res {
    let mut said = std::fs::File::create(std::env::args().nth(1).unwrap_or("target/scenes".into()))?;
    let mut bus = Bus::connect()?;
    let (_, mut handles) = bus.call("compositor", "connect-screen", map([]), &[])?;
    let channel = Channel::from_handle(handles.remove(0));
    let mut composer = Composer::new(Painter::without_card()?);
    println!("drawing with {}", composer.painter.name());
    let send = |i: Input| channel.send(&encode(&i), &[]);
    send(Input::Compose { scenes: true })?;
    send(Input::Pointer { x: 100, y: 90 })?;
    bus.ready()?;
    // They take turns, as on a screen, so that each has missed something.
    let mut canvases = vec![];
    let mut last: Vec<Picture> = vec![];
    let (mut is_new, mut good, mut bad, mut scenes) = (false, 0, 0, 0);
    loop {
        while let Some((message, handle, pictures)) = next_whole::<Show>(&channel)? {
            match message {
                Show::Memory { width, height, .. } => {
                    let new = (0..3).map(|_| composer.painter.canvas((width, height), false));
                    canvases = new.collect::<Result<_, _>>()?;
                }
                // From before it knew.
                Show::Frame { memory, frame } => send(Input::Done { memory, frame })?,
                Show::Buffer { number } => composer.add(number, handle)?,
                Show::Lent { number, layout } => composer.add_lent(number, handle, layout)?,
                Show::Read { number } => composer.read(number, handle)?,
                Show::Forget { number } => composer.forget(number),
                // Only for those that ask.
                Show::Pointer { .. } => {}
                Show::Scene { number, .. } => {
                    canvases.rotate_left(1);
                    composer.draw(canvases.first().ok_or("no size")?, &pictures)?;
                    send(Input::Shown { scene: number })?;
                    (last, is_new, scenes) = (pictures, true, scenes + 1);
                }
            }
        }
        let sources = [Wait::read(bus.source()), Wait::read(&channel)];
        if wait(&sources, Some(Duration::from_millis(100)))?.contains(&true) {
            while let Some(call) = bus.next_call()? {
                bus.reply(&call, Err("no methods here".into()))?;
            }
            continue;
        }
        if is_new {
            // Something may have changed this very moment.
            if let Err(e) = compare(&mut bus, canvases.first().ok_or("no size")?) {
                bad += 1;
                if bad == 20 {
                    return Err(e);
                }
                continue;
            }
            (is_new, bad) = (false, 0);
            // The last one is the pointer.
            if let [.., top, _] = &last[..] {
                writeln!(said, "{} pictures, the top one at {}, {}", last.len(), top.x, top.y)?;
                good += 1;
                // Leave earlier, if we should.
                let corner = last.last().is_some_and(|p| p.x <= 0 && p.y <= 0);
                if corner && std::env::args().nth(2).is_some_and(|a| a == "leave") {
                    println!("ok    {scenes} scenes, {good} of them compared");
                    return Ok(());
                }
            } else if good > 0 {
                println!("ok    {scenes} scenes, {good} of them compared");
                return Ok(());
            }
        }
    }
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}
