// SPDX-License-Identifier: MIT
//! The compositor. Headless for now: the screen is a block of memory, and
//! input comes from the debug interface.
//!
//!     bw-compositor [WIDTHxHEIGHT]
//!
//! Apps never connect here, only interface layers. Bus methods:
//!
//! - `connect-layer` (needs `layer`): returns the handles for `bwwm::Client`. With
//!   the `shell` grant too, the layer may place panels and hears about windows.
//! - `windows`, `thumbnail {id, width, height}`, `control {id, action}` (need
//!   `shell` or `debug`): list windows from back to front, look at one, and
//!   `activate`, `minimize`, `maximize` or `close` it.
//! - `screenshot {pointer}` (true to have the pointer in it), `pointer`, `button`, `scroll`, `key`, `close` (need
//!   `debug`): inspect and drive the desktop. Input takes the same path that
//!   real devices will.
mod desktop;
mod pointer;
mod screen;

use bwbus::{map, until_session_ends, Bus, Call, Value};
use bwos::{wait, Handle, SharedMemory, Wait};
use desktop::Desktop;
use screen::Screen;
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_micros(16_667);

type Answer = Result<(Value, Vec<Handle>), String>;

fn serve(call: &Call, desktop: &mut Desktop, screen: &mut Screen) -> Answer {
    let need = |grant: &str| {
        if call.granted(grant) {
            Ok(())
        } else {
            Err(format!("needs the {grant} grant"))
        }
    };
    if call.member == "connect-layer" {
        need("layer")?;
        return Ok((map([]), desktop.add_layer(&call.from, call.granted("shell"), screen).map_err(|e| e.to_string())?));
    }
    if !matches!(call.member.as_str(), "windows" | "thumbnail" | "control") || !call.granted("shell") {
        need("debug")?;
    }
    let int = |key: &str| {
        let v = call.body.get(key).and_then(Value::int).and_then(|v| i32::try_from(v).ok());
        v.ok_or(format!("{key} must be a number"))
    };
    let unsigned = |key: &str| int(key).and_then(|v| u32::try_from(v).map_err(|_| format!("{key} can't be negative")));
    let pressed = || call.body.get("pressed").and_then(Value::bool).ok_or("pressed must be true or false");
    match call.member.as_str() {
        "windows" => {
            if call.granted("shell") {
                desktop.list_seen();
            }
            let list = desktop.windows().map(|(w, focused)| {
                map([
                    ("id", (w.id as i64).into()),
                    ("app", desktop.app(w).into()),
                    ("ordinary", w.is_ordinary().into()),
                    ("minimized", w.minimized.into()),
                    ("title", w.record.title.as_str().into()),
                    ("x", (w.rect.x as i64).into()),
                    ("y", (w.rect.y as i64).into()),
                    ("width", (w.rect.w as i64).into()),
                    ("height", (w.rect.h as i64).into()),
                    ("focused", focused.into()),
                    ("popup", w.record.popup.is_some().into()),
                    ("dragged", desktop.is_dragged(w).into()),
                    ("maximized", (w.state != 0).into()),
                ])
            });
            return Ok((Value::List(list.collect()), vec![]));
        }
        "screenshot" => {
            if desktop.needs_drawing() {
                desktop.present(screen);
            }
            let pointer = call.body.get("pointer").and_then(Value::bool) == Some(true);
            let pointer = pointer.then(|| desktop.pointer());
            let handle = screen.capture(pointer).and_then(|m| m.handle()).map_err(|e| e.to_string())?;
            return Ok((
                map([("width", (screen.w as i64).into()), ("height", (screen.h as i64).into())]),
                vec![handle],
            ));
        }
        "thumbnail" => {
            let side = |key| unsigned(key).map(|v| v.clamp(1, 1024));
            let (w, h, pixels) = desktop.thumbnail(unsigned("id")?, side("width")?, side("height")?)?;
            let memory = SharedMemory::create(pixels.len() * 4).map_err(|e| e.to_string())?;
            memory.copy_in(0, &pixels);
            let handle = memory.handle().map_err(|e| e.to_string())?;
            return Ok((map([("width", (w as i64).into()), ("height", (h as i64).into())]), vec![handle]));
        }
        "control" => {
            let action = call.body.get("action").and_then(Value::str).ok_or("action must be text")?;
            desktop.control(unsigned("id")?, action)?;
        }
        "pointer" => desktop.move_pointer(int("x")?, int("y")?, screen),
        "button" => match unsigned("button")? {
            b @ 1..=3 => desktop.press_button(b, pressed()?),
            _ => return Err("button must be 1, 2 or 3".into()),
        },
        "scroll" => desktop.scroll(int("x")?, int("y")?),
        "key" => desktop.press_key(unsigned("code")?, pressed()?),
        "close" => {
            let title = call.body.get("title").and_then(Value::str).ok_or("title must be text")?;
            if desktop.close(title) == 0 {
                return Err(format!("no window titled {title}"));
            }
        }
        m => return Err(format!("compositor has no method {m}")),
    }
    Ok((map([]), vec![]))
}

fn size(arg: Option<String>) -> Result<(i32, i32), String> {
    let text = arg.unwrap_or("1280x720".into());
    let parse = |s: &str| s.parse().ok().filter(|v| (1..=bwwm::MAX_SIZE as i32).contains(v));
    text.split_once('x').and_then(|(w, h)| Some((parse(w)?, parse(h)?))).ok_or(format!("bad screen size {text}"))
}

fn run(w: i32, h: i32) -> std::io::Result<()> {
    let mut screen = Screen::new(w, h);
    let mut desktop = Desktop::default();
    let mut bus = Bus::connect()?;
    bus.ready()?;
    let mut shown = Instant::now() - FRAME;
    loop {
        while let Some(call) = bus.next_call()? {
            let answer = serve(&call, &mut desktop, &mut screen);
            bus.reply(&call, answer)?;
        }
        // Pace drawing like a real display would.
        let due = shown + FRAME;
        if desktop.needs_drawing() && Instant::now() >= due {
            desktop.present(&mut screen);
            shown = Instant::now();
        }
        desktop.flush();
        let timeout = desktop.needs_drawing().then(|| due.max(shown + FRAME).saturating_duration_since(Instant::now()));
        let (ids, mut waits): (Vec<u32>, Vec<Wait>) = desktop.sources().map(|(id, s)| (id, Wait::read(s))).unzip();
        waits.push(Wait::read(bus.source()));
        let ready = wait(&waits, timeout)?;
        for (id, _) in ids.into_iter().zip(ready).filter(|(_, r)| *r) {
            desktop.read_layer(id);
        }
    }
}

fn main() {
    let result =
        size(std::env::args().nth(1)).and_then(|(w, h)| until_session_ends(run(w, h)).map_err(|e| e.to_string()));
    if let Err(e) = result {
        eprintln!("compositor: {e}");
        std::process::exit(1);
    }
}
