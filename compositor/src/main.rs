// SPDX-License-Identifier: MIT
//! The compositor. Its screen is a block of memory. A program can show that
//! somewhere and send input, and the debug interface can do the same.
//!
//!     bw-compositor [WIDTHxHEIGHT[+X+Y]]...
//!
//! With several sizes there are several monitors, the main one first. They are
//! next to each other if it doesn't say where.
//!
//! Apps never connect here, only interface layers. Bus methods:
//!
//! - `connect-layer` (needs `layer`): returns the handles for `bwwm::Client`. With
//!   the `shell` grant too, the layer may place panels and hears about windows.
//! - `connect-screen` (needs `screen`): returns a channel as in [`bwwm::output`], and where the pointer is, `x` and `y`,
//!   if it was used before. `holds` says that it knows [`bwwm::output::Input::MovesPointer`]. One program at a time can
//!   have it.
//! - `windows`, `thumbnail {id, width, height}`, `icon {id}`, `control {id, action}` (need
//!   `shell` or `debug`): list windows from back to front, look at one, and
//!   `activate`, `minimize`, `maximize` or `close` it, or `float` a tile, or not. A window's `icon` in the list is
//!   another number for each picture, or 0 if the app has none for it.
//! - `workspaces`, `show-workspace {monitor, workspace}`, `move-to-workspace {id, workspace}` (need `shell` or
//!   `debug`): for each monitor which one it shows, whether the pointer is there, and what the others are like, go
//!   to one, and take a window there. Each monitor counts its own from 1.
//! - `tile {monitor, tiled}` (needs `shell` or `debug`): have the windows of the workspace that it shows as tiles,
//!   or not.
//! - `session`, `restore {session}` (need `shell` or `debug`): how all windows are, and have those that open from now on
//!   go where windows of the same apps were, on the same workspaces. The latter works once and says whether that was
//!   the `first` time. What the session is like is only for the compositor to understand.
//! - `habits {swap-escape, caps-key, num-key, scroll-key, locks, hover, hover-delay, hover-margin, lock-after, lock-asleep, tiling}` (needs `shell` or `debug`):
//!   how the user likes to work. Whether Caps Lock and Escape change places, whether the pointer selects windows
//!   without a click, after how many ms, and how many pixels around edges don't count. After how many seconds
//!   without input the screen locks, or 0, and whether it does when the computer wakes up. And whether
//!   windows are tiles on workspaces that weren't used yet.
//! - `lock` (needs `shell`, `lock` or `debug`): lock the screen. From then on only the layer of a program with the
//!   `lock` grant shows and gets input. Fails if there is none. If it ends, the screen stays locked and empty until
//!   it is back.
//! - `ask-tool {name}` (needs `shell` or `debug`): do what the keys for `screenshot` or `history` do. Fails if no program
//!   is running that does it.
//! - `unlock` (needs `lock`): for that program, after it has checked the password.
//! - `stay-awake {seconds}` (needs `awake`): don't lock the screen by itself for this long, up to a minute. A program
//!   that wants more has to ask again in time, and ends it with 0. Then the time until it locks starts again.
//! - `hand-over` (only systemb): become the next version. See `desktop/keep.rs`.
//! - `screenshot {pointer}` (true to have the pointer in it), `pointer`, `button`, `scroll`, `key`, `close` (need
//!   `debug`): inspect and drive the desktop. Input takes the same path that
//!   real devices will. While the screen is locked, only the lock can be seen and used this way too.
//! - `screenshot {separate: true}` (the same, or `screenshot`): all windows back to front with a picture of each, also
//!   those that can't be seen now, and those of the shell. See `desktop/separate.rs`.
mod desktop;
mod memory;
mod output;
mod pointer;
mod screen;
mod spaces;
mod tiles;

use bw_abi::{In, Keep, Out, State};
use bwbus::{map, until_session_ends, Bus, Call, Value, HAND_OVER, SYSTEMB};
use bwos::{wait, Handle, SharedMemory, Wait};
use bwwm::monitors::{are_possible, Monitors};
use bwwm::Area;
use desktop::separate::together;
use desktop::{Desktop, Habits, Hover, Workspace};
use output::Output;
use screen::Screen;
use std::time::{Duration, Instant};

/// Without a program that shows the screen.
const FRAME: Duration = Duration::from_micros(16_667);

type Answer = Result<(Value, Vec<Handle>), String>;

fn serve(call: &Call, desktop: &mut Desktop, screen: &mut Screen, output: &mut Option<Output>) -> Answer {
    let need = |grant: &str| {
        if call.granted(grant) {
            Ok(())
        } else {
            Err(format!("needs the {grant} grant"))
        }
    };
    if call.member == "connect-layer" {
        need("layer")?;
        return Ok((map([]), {
            let handles = desktop.add_layer(&call.from, call.granted("shell"), call.granted("lock"));
            if call.granted("screenshot") {
                desktop.takes_screenshots(&call.from);
            }
            if call.granted("history") {
                desktop.keeps_history(&call.from);
            }
            handles.map_err(|e| e.to_string())?
        }));
    }
    if call.member == "connect-screen" {
        need("screen")?;
        if output.is_some() {
            return Err("another program shows the screen".into());
        }
        let (new, handle) = Output::new(screen, desktop.monitors()).map_err(|e| e.to_string())?;
        *output = Some(new);
        let mut body = map([("holds", true.into()), ("gestures", true.into())]);
        if let (Some((x, y)), Value::Map(body)) = (desktop.last_pointer(), &mut body) {
            body.extend([("x".to_string(), i64::from(x).into()), ("y".to_string(), i64::from(y).into())]);
        }
        return Ok((body, vec![handle]));
    }
    if call.member == "unlock" {
        need("lock")?;
        desktop.unlock();
        return Ok((map([]), vec![]));
    }
    if call.member == "stay-awake" {
        need("awake")?;
        let seconds = call.body.get("seconds").and_then(Value::int).ok_or("seconds must be a number")?;
        desktop.stay_awake(&call.from, seconds.clamp(0, 60) as u64);
        return Ok((map([]), vec![]));
    }
    // The shell has those with which the user starts apps.
    if call.member == "want-shortcuts" {
        ["layer", "shortcuts"].iter().any(|g| call.granted(g)).then_some(()).ok_or("needs the shortcuts grant")?;
        return Ok((desktop.shortcuts.want(&call.from, call.granted("shell"), &call.body)?, vec![]));
    }
    // For the settings.
    if call.member == "app-shortcuts" {
        need("layer")?;
        let from = call.body.get("from").and_then(Value::int).unwrap_or(0).max(0);
        return Ok((desktop.shortcuts.list(from as usize, &call.from), vec![]));
    }
    if call.member == "record-shortcut" {
        need("layer")?;
        desktop.record_shortcut(&call.from)?;
        return Ok((map([]), vec![]));
    }
    if call.member == "gone" && call.from == SYSTEMB {
        let program = call.body.get("program").and_then(Value::str).unwrap_or_default();
        desktop.shortcuts.gone(program);
        return Ok((map([]), vec![]));
    }
    if call.member == "lock" && call.granted("lock") {
        desktop.lock()?;
        return Ok((map([]), vec![]));
    }
    const FOR_SHELL: [&str; 14] = [
        "session",
        "ask-tool",
        "restore",
        "tile",
        "lock",
        "windows",
        "thumbnail",
        "icon",
        "control",
        "habits",
        "screenshot",
        "workspaces",
        "show-workspace",
        "move-to-workspace",
    ];
    // The screenshot tool takes pictures and nothing else, and never of a locked screen.
    let is_tool = call.member == "screenshot" && call.granted("screenshot") && !desktop.is_locked();
    if !is_tool && (!FOR_SHELL.contains(&call.member.as_str()) || !call.granted("shell")) {
        need("debug")?;
        const WHILE_LOCKED: [&str; 7] = ["windows", "screenshot", "lock", "pointer", "button", "scroll", "key"];
        if desktop.is_locked() && !WHILE_LOCKED.contains(&call.member.as_str()) {
            return Err("the screen is locked".into());
        }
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
            let list = desktop.windows(call.granted("shell")).map(|(w, focused)| {
                map([
                    ("id", (w.id as i64).into()),
                    ("app", desktop.app(w).into()),
                    ("order", (w.order as i64).into()),
                    ("ordinary", w.is_listed().into()),
                    ("minimized", w.minimized.into()),
                    ("title", w.record.title.as_str().into()),
                    ("x", (w.rect.x as i64).into()),
                    ("y", (w.rect.y as i64).into()),
                    ("width", (w.rect.w as i64).into()),
                    ("height", (w.rect.h as i64).into()),
                    ("focused", focused.into()),
                    ("icon", w.icon.as_ref().map_or(0, |i| i.number as i64).into()),
                    ("popup", w.record.popup.is_some().into()),
                    ("dragged", desktop.is_dragged(w).into()),
                    ("maximized", (w.state != 0).into()),
                    ("tiled", desktop.is_tile(w).into()),
                    ("monitor", (desktop.monitor_with(w) as i64).into()),
                    ("shown", desktop.is_here(w).into()),
                ])
            });
            return Ok((Value::List(list.collect()), vec![]));
        }
        "screenshot" if call.body.get("separate").and_then(Value::bool) == Some(true) => {
            let all = desktop.separate();
            let parts: Vec<_> = all.iter().flat_map(|s| s.parts()).collect();
            output.iter_mut().for_each(|o| o.read_for_us(&parts));
            let taken = together(&all).and_then(|(list, m)| Ok((list, m.handle()?)));
            parts.iter().for_each(|p| p.pixels.set_copy(None));
            let (list, handle) = taken.map_err(|e| e.to_string())?;
            let (x, y) = desktop.pointer().0;
            let mut about =
                map([("width", screen.w), ("height", screen.h), ("x", x), ("y", y)]
                    .map(|(k, v)| (k, i64::from(v).into())));
            if let Value::Map(about) = &mut about {
                about.insert("windows".into(), list);
            }
            return Ok((about, vec![handle]));
        }
        "screenshot" => {
            if output.as_ref().is_some_and(|o| o.takes_scenes()) {
                // Nobody else draws here, and this doesn't count as shown.
                draw_all(desktop, screen, output);
            } else if desktop.needs_drawing() {
                present(desktop, screen, output);
            }
            let pointer = call.body.get("pointer").and_then(Value::bool) == Some(true);
            let pointer = pointer.then(|| desktop.pointer());
            let handle = screen.capture(pointer).and_then(|m| m.handle()).map_err(|e| e.to_string())?;
            let (x, y) = desktop.pointer().0;
            let about = [("width", screen.w), ("height", screen.h), ("x", x), ("y", y)];
            return Ok((map(about.map(|(k, v)| (k, i64::from(v).into()))), vec![handle]));
        }
        "thumbnail" => {
            let side = |key| unsigned(key).map(|v| v.clamp(1, 1024));
            let (id, width, height) = (unsigned("id")?, side("width")?, side("height")?);
            let mut parts = desktop.parts_of(id);
            parts.retain(|p| p.pixels.is_closed());
            output.iter_mut().for_each(|o| o.read_for_us(&parts.iter().collect::<Vec<_>>()));
            let thumbnail = desktop.thumbnail(id, width, height);
            parts.iter().for_each(|p| p.pixels.set_copy(None));
            let (w, h, pixels) = thumbnail?;
            let memory = SharedMemory::create(pixels.len() * 4).map_err(|e| e.to_string())?;
            memory.copy_in(0, &pixels);
            let handle = memory.handle().map_err(|e| e.to_string())?;
            return Ok((map([("width", (w as i64).into()), ("height", (h as i64).into())]), vec![handle]));
        }
        "icon" => {
            let id = unsigned("id")?;
            let icon = desktop.windows(true).find(|(w, _)| w.id == id).and_then(|(w, _)| w.icon.as_ref());
            let icon = icon.ok_or("no icon")?;
            let memory = SharedMemory::create(icon.pixels.len() * 4).map_err(|e| e.to_string())?;
            memory.copy_in(0, &icon.pixels);
            let handle = memory.handle().map_err(|e| e.to_string())?;
            return Ok((
                map([("side", (icon.side as i64).into()), ("icon", (icon.number as i64).into())]),
                vec![handle],
            ));
        }
        "lock" => desktop.lock()?,
        "ask-tool" => {
            let name = call.body.get("name").and_then(Value::str).ok_or("name must be text")?;
            if !desktop.ask_tool(name) {
                return Err(format!("no program is running that does this: {name}"));
            }
        }
        "control" => {
            let action = call.body.get("action").and_then(Value::str).ok_or("action must be text")?;
            desktop.control(unsigned("id")?, action)?;
        }
        "workspaces" => {
            let one =
                |w: &Workspace| map([("used", w.used.into()), ("calls", w.calls.into()), ("tiled", w.tiled.into())]);
            let pointer = desktop.pointer_monitor();
            let row = |(i, (shown, all)): (usize, (usize, Vec<Workspace>))| {
                map([
                    ("shown", (shown as i64 + 1).into()),
                    ("pointer", (i == pointer).into()),
                    ("workspaces", Value::List(all.iter().map(one).collect())),
                ])
            };
            return Ok((Value::List(desktop.workspaces().into_iter().enumerate().map(row).collect()), vec![]));
        }
        "show-workspace" => {
            let place = (unsigned("workspace")? as usize).checked_sub(1).ok_or("they count from 1")?;
            desktop.show_space(unsigned("monitor")? as usize, place);
        }
        "move-to-workspace" => {
            let place = (unsigned("workspace")? as usize).checked_sub(1).ok_or("they count from 1")?;
            desktop.take_to_space(unsigned("id")?, place)?;
        }
        "session" => return Ok((desktop.describe(), vec![])),
        "restore" => {
            let first = desktop.restore(call.body.get("session").unwrap_or(&map([])));
            return Ok((map([("first", first.into())]), vec![]));
        }
        "tile" => {
            let tiled = call.body.get("tiled").and_then(Value::bool).ok_or("tiled must be true or false")?;
            desktop.set_tiled(unsigned("monitor")? as usize, tiled);
        }
        "habits" => {
            let on = |key: &str| call.body.get(key).and_then(Value::bool).ok_or(format!("{key} must be true or false"));
            let delay = Duration::from_millis(unsigned("hover-delay")?.min(10_000) as u64);
            let hover = Hover { delay, margin: int("hover-margin")?.clamp(0, 1000) };
            let after = Some(unsigned("lock-after")?).filter(|s| *s > 0).map(|s| Duration::from_secs(s as u64));
            let key = |name: &str| call.body.get(name).and_then(Value::int).and_then(|k| u32::try_from(k).ok());
            let lock_keys = key("caps-key").zip(key("num-key")).zip(key("scroll-key")).map(|((c, n), s)| (c, n, s));
            if let Some(on) = key("locks") {
                desktop.begin_locks(on & (bwwm::CAPS_LOCK | bwwm::NUM_LOCK | bwwm::SCROLL_LOCK));
            }
            desktop.shortcuts.choose(call.body.get("shortcuts"));
            desktop.habits = Habits {
                lock_keys,
                swap_escape: on("swap-escape")?,
                hover: on("hover")?.then_some(hover),
                lock_after: after,
                lock_asleep: on("lock-asleep")?,
                tiling: on("tiling")?,
            };
        }
        // A mouse goes on from where the pointer is, which something may have kept in its place.
        "pointer" => {
            let is_mouse = call.body.get("mouse").and_then(Value::bool) == Some(true);
            desktop.point_at(int("x")?, int("y")?, is_mouse);
        }
        "button" => match unsigned("button")? {
            b @ 1..=3 => desktop.press_button(b, pressed()?),
            _ => return Err("button must be 1, 2 or 3".into()),
        },
        "scroll" => desktop.scroll(int("x")?, int("y")?),
        "key" => desktop.press_real_key(unsigned("code")?, pressed()?),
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

fn monitors(mut args: Vec<String>) -> Result<Vec<Area>, String> {
    if args.is_empty() {
        args.push("1280x720".into());
    }
    let mut all = vec![];
    let mut next = 0u32;
    for text in args {
        let parse = || {
            let (size, at) = text.split_once('+').map_or((&*text, None), |(size, at)| (size, Some(at)));
            let (w, h) = size.split_once('x')?;
            let (x, y) = match at {
                Some(at) => at.split_once('+').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))?,
                None => (next, 0),
            };
            Some(Area { x, y, w: w.parse().ok()?, h: h.parse().ok()? })
        };
        let area = parse().filter(|a| are_possible(&[*a])).ok_or(format!("bad screen size {text}"))?;
        next = area.x + area.w;
        all.push(area);
    }
    if are_possible(&all) {
        Ok(all)
    } else {
        Err("too many monitors".into())
    }
}

/// Draw what somebody else draws on the screen.
fn draw_all(desktop: &Desktop, screen: &mut Screen, output: &mut Option<Output>) {
    let parts = desktop.parts();
    output.iter_mut().for_each(|o| o.read_for_us(&parts.iter().collect::<Vec<_>>()));
    screen.draw(&parts);
    parts.iter().for_each(|p| p.pixels.set_copy(None));
}

/// Draw the screen in memory.
fn present(desktop: &mut Desktop, screen: &mut Screen, output: &mut Option<Output>) {
    let parts = desktop.scene();
    let changed = screen.update(&parts);
    desktop.shown(&parts.iter().map(|p| p.drawn()).collect::<Vec<_>>());
    output.iter_mut().for_each(|o| o.old |= changed);
}

/// The screen is only in memory again.
fn lose(output: &mut Option<Output>, desktop: &mut Desktop, why: std::io::Error) {
    if why.kind() != std::io::ErrorKind::BrokenPipe {
        eprintln!("compositor: dropped the program that shows the screen: {why}");
    }
    *output = None;
    desktop.end_gesture();
    desktop.release_all();
    desktop.set_direct(false);
    // Scenes that it still had to show won't be, so that apps would wait.
    desktop.redraw();
}

/// All that the next version of this program has to know.
struct Compositor {
    protocols: Protocols,
    desktop: Desktop,
    output: Option<Output>,
    bus: Bus,
    /// By which systemb has asked for it.
    call: Call,
}
bw_abi::keep!(struct Compositor { protocols, desktop, output, bus, call });

/// Those of layers and of the program that shows the screen, which go on as they are.
struct Protocols;

impl Keep for Protocols {
    fn write(&self, out: &mut Out) -> State {
        (bwwm::VERSION, bwwm::output::VERSION).write(out)
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        match (u32::read(&state.list()?[0], from)?, u32::read(&state.list()?[1], from)?) {
            (bwwm::VERSION, bwwm::output::VERSION) => Ok(Protocols),
            _ => Err("other programs speak a different protocol version".into()),
        }
    }
}

fn begin(areas: &[Area]) -> std::io::Result<(Desktop, Option<Output>, Bus)> {
    let mut desktop = Desktop::default();
    desktop.set_monitors(Monitors::new(areas), (0..areas.len() as u32).collect());
    let mut bus = Bus::connect()?;
    bus.ready()?;
    Ok((desktop, None, bus))
}

fn run(earlier: Option<Compositor>, areas: &[Area]) -> std::io::Result<()> {
    let (mut desktop, mut output, mut bus) = match earlier {
        Some(c) => {
            c.bus.took_over(&c.call)?;
            (c.desktop, c.output, c.bus)
        }
        None => begin(areas)?,
    };
    let (w, h) = desktop.monitors().around();
    let mut screen = Screen::new(w, h);
    let mut naps = bwos::Naps::new()?;
    let mut shown = Instant::now() - FRAME;
    loop {
        // First, so that nothing else shows on waking up.
        if naps.just_ended() {
            desktop.woke_up();
        }
        let mut hands_over = None;
        while let Some(call) = bus.next_call()? {
            if call.member == HAND_OVER && call.from == SYSTEMB {
                hands_over = Some(call);
                continue;
            }
            let answer = serve(&call, &mut desktop, &mut screen, &mut output);
            bus.reply(&call, answer)?;
        }
        for (to, member, body) in desktop.shortcuts.take_posts() {
            bus.post(&to, member, body)?;
        }
        if let Some(call) = hands_over {
            let all = Compositor { protocols: Protocols, desktop, output, bus, call };
            all.bus.hand_over(&all.call, &all)?;
            // It didn't work.
            (desktop, output, bus) = (all.desktop, all.output, all.bus);
        }
        desktop.select_hovered();
        desktop.end_shake();
        desktop.find_fonts();
        desktop.watch_panels();
        desktop.go_on_unseen();
        desktop.watch_idle();
        desktop.tell_used();
        // Before drawing, so that nothing shows where it doesn't stay.
        desktop.arrange();
        desktop.watch_holding();
        desktop.watch_gesture();
        desktop.watch_keys();
        // Pace drawing like a real display would.
        let pace = |o: &Option<Output>| o.as_ref().map_or(FRAME, Output::pace);
        let is_due = |d: &Desktop, o: &Option<Output>| match o {
            Some(o) if o.takes_scenes() => o.is_due(d),
            Some(o) => d.needs_drawing() || o.is_due(d),
            None => d.needs_drawing(),
        };
        if let Some(o) = &mut output {
            o.go_on(&mut desktop);
        }
        if let Some(Err(e)) = output.as_mut().map(|o| {
            o.tell_pointer(&desktop, &mut screen)?;
            o.tell_room(&mut desktop)?;
            o.tell_locks(desktop.locks())
        }) {
            lose(&mut output, &mut desktop, e);
        }
        if is_due(&desktop, &output) && Instant::now() >= shown + pace(&output) {
            let scenes = output.as_ref().is_some_and(Output::takes_scenes);
            if !scenes && desktop.needs_drawing() {
                present(&mut desktop, &mut screen, &mut output);
            }
            let shows = output.as_mut().filter(|o| o.is_due(&desktop)).map(|o| match scenes {
                true => o.show_scene(&mut desktop, &mut screen),
                false => o.show(&desktop, &mut screen),
            });
            if let Some(Err(e)) = shows {
                lose(&mut output, &mut desktop, e);
            }
            shown = Instant::now();
        }
        desktop.flush();
        for (to, member, body) in desktop.shortcuts.take_posts() {
            bus.post(&to, member, body)?;
        }
        let next = is_due(&desktop, &output).then(|| shown + pace(&output));
        let next = next.into_iter().chain(output.as_ref().and_then(Output::patience)).chain(desktop.selects_at());
        let next = next
            .chain(desktop.forgets_at())
            .chain(desktop.left_until())
            .chain(desktop.panels_at())
            .chain(desktop.unseen_at())
            .chain(desktop.locks_at())
            .chain(desktop.tells_used_at())
            .chain(desktop.shrinks_at())
            .chain(desktop.finds_fonts_at())
            .chain(desktop.gives_in_at())
            .min();
        let timeout = next.map(|t| t.saturating_duration_since(Instant::now()));
        let (ids, mut waits): (Vec<u32>, Vec<Wait>) = desktop.sources().map(|(id, s)| (id, Wait::read(s))).unzip();
        waits.extend([Wait::read(bus.source()), Wait::read(&naps)]);
        waits.extend(output.as_ref().map(|o| Wait::read(&o.channel)));
        let ready = wait(&waits, timeout)?;
        let input = output.is_some() && ready[ready.len() - 1];
        for (id, _) in ids.into_iter().zip(ready).filter(|(_, r)| *r) {
            desktop.read_layer(id);
        }
        if let Some(Err(e)) = output.as_mut().filter(|_| input).map(|o| o.read(&mut desktop, &mut screen)) {
            lose(&mut output, &mut desktop, e);
        }
    }
}

fn main() {
    let earlier = bw_abi::take_over::<Compositor>();
    let result = monitors(std::env::args().skip(1).collect())
        .and_then(|m| until_session_ends(run(earlier, &m)).map_err(|e| e.to_string()));
    if let Err(e) = result {
        eprintln!("compositor: {e}");
        std::process::exit(1);
    }
}
