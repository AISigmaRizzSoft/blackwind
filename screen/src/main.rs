// SPDX-License-Identifier: MIT
//! Shows a BlackWind session on the computer's own screen, and gives it the
//! keyboard and mouse.
//!
//!     bw-screen [MONITOR]... [/dev/dri/renderD128] [--draw-pointer]
//!
//! It uses all monitors that are connected to one graphics card, or only those with
//! the names that are given, such as `HDMI-A-1`. The user decides where they are, see
//! [`arrange`]. Each shows new pictures as fast as it can by itself.
//!
//! That graphics card puts the windows together if it can, or another one if said
//! so. With `/dev/null` none does. The compositor knows nothing of all this, see
//! [`bwwm::output`]. If this crashes and starts again, all windows are still there.
//!
//! The graphics card also shows the pointer over everything else, so that moving it
//! draws nothing. If that goes wrong, `--draw-pointer` makes it a part of the picture.
//!
//! Ctrl+Alt+F1 to F12 go to other sessions and text consoles.
//!
//! Bus methods, which need `layer`:
//!
//! - `monitors`: lists those that are connected from left to right, each with `name`,
//!   `width`, `height`, `row`, `main` and `on`. Rows go from top to bottom.
//! - `arrange {monitors}`: changes and remembers that. The list is the same, but
//!   needs no sizes. Answers like `monitors`.
mod arrange;

use arrange::{Arrangement, Real};
use bw_crash::render;
use bwbus::{map, Bus, Call, Value};
use bwos::console::{Console, Event, Found, Pointer};
use bwos::gpu::RenderDevice;
use bwos::{wait, Access, Channel, SharedMemory, Wait};
use bwwm::monitors::{id_of, Monitors};
use bwwm::output::{encode, next_whole, Input, Show, FRAMES};
use bwwm::scene::Card;
use bwwm::{Area, Gesture, Motion, FINE, WHOLE};
use std::io::{Error, Result};
use std::path::Path;

const CTRL: [u32; 2] = [29, 97];
const ALT: [u32; 2] = [56, 100];

/// The number of an F key.
fn function_key(code: u32) -> Option<u32> {
    match code {
        59..=68 => Some(code - 58),
        87 | 88 => Some(code - 76),
        _ => None,
    }
}

/// Turns what devices do into what the desktop understands.
#[derive(Default)]
struct Devices {
    /// Two keyboards can hold the same key.
    keys: Vec<u32>,
    buttons: Vec<u32>,
    at: (f64, f64),
    /// Until then the pointer is in the middle of the main one.
    moved: bool,
    /// Less than a whole step of scrolling.
    rest: (f64, f64),
    monitors: Monitors,
    /// The compositor wants to know what mice do, and says where the pointer has to stay.
    holds: bool,
    room: Option<Area>,
    /// The compositor knows what fingers do on touchpads.
    gestures: bool,
    /// The last place that a device with places said.
    place: Option<(f64, f64)>,
    /// Another session has them.
    away: bool,
}

/// What to do about an event.
#[derive(Debug, PartialEq)]
enum Do {
    Send(Input),
    SwitchTo(u32),
}

fn finely((x, y): (f64, f64), raw: (f64, f64)) -> Motion {
    let fine = |v: f64| (v * FINE as f64).round() as i32;
    Motion { x: fine(x), y: fine(y), raw_x: fine(raw.0), raw_y: fine(raw.1) }
}

impl Devices {
    fn arrange(&mut self, monitors: Monitors) -> Input {
        self.monitors = monitors;
        if !self.moved {
            self.at = self.on_main(0.5, 0.5);
        }
        self.move_to(self.at)
    }

    /// Where it was before this program started again.
    fn start_at(&mut self, x: f64, y: f64) {
        (self.at, self.moved) = ((x, y), true);
    }

    /// From 0 to 1 across it.
    fn on_main(&self, x: f64, y: f64) -> (f64, f64) {
        let (left, top, w, h) = self.monitors.main().place();
        (left as f64 + x * (w - 1) as f64, top as f64 + y * (h - 1) as f64)
    }

    fn place(&self) -> (i32, i32) {
        (self.at.0 as i32, self.at.1 as i32)
    }

    fn pointer(&self) -> Input {
        let (x, y) = self.place();
        Input::Pointer { x, y }
    }

    fn move_to(&mut self, (x, y): (f64, f64)) -> Input {
        let whole = (x.floor() as i32, y.floor() as i32);
        let near = self.monitors.nearest(whole.0, whole.1);
        // Beside all of them it stays on the same one, and goes on along its edge.
        let (nx, ny) = if near == whole { near } else { self.monitors.on(self.place(), whole) };
        let one = |wanted: f64, whole: i32, near: i32| if whole == near { wanted } else { near as f64 };
        self.at = (one(x, whole.0, nx), one(y, whole.1, ny));
        if let Some(r) = self.room {
            let within = |v: f64, from: u32, size: u32| v.clamp(from as f64, (from + size - 1) as f64);
            self.at = (within(self.at.0, r.x, r.w), within(self.at.1, r.y, r.h));
        }
        self.pointer()
    }

    /// Do what the compositor says with [`Show::Keep`].
    fn keep(&mut self, area: Area, by: (i32, i32)) -> Option<Input> {
        self.room = Some(area).filter(|a| a.w > 0 && a.h > 0);
        let to = self.move_to((self.at.0 + by.0 as f64, self.at.1 + by.1 as f64));
        // Nobody should see the pointer again before the mouse is back.
        (!self.away).then_some(to)
    }

    fn motion(&self, by: (f64, f64), raw: (f64, f64)) -> Option<Do> {
        let motion = finely(by, raw);
        (self.holds && motion != Motion::default()).then_some(Do::Send(Input::Motion(motion)))
    }

    fn event(&mut self, event: Event) -> Vec<Do> {
        let send = |i| vec![Do::Send(i)];
        match event {
            Event::Key { code, pressed: true } => {
                let is_first = !self.keys.contains(&code);
                self.keys.push(code);
                let has = |any: [u32; 2]| self.keys.iter().any(|k| any.contains(k));
                match function_key(code).filter(|_| has(CTRL) && has(ALT)) {
                    Some(n) => vec![Do::SwitchTo(n)],
                    None if is_first => send(Input::Key { code, pressed: true }),
                    None => vec![],
                }
            }
            Event::Key { code, .. } => {
                let Some(i) = self.keys.iter().position(|k| *k == code) else { return vec![] };
                self.keys.swap_remove(i);
                match self.keys.contains(&code) {
                    true => vec![],
                    false => send(Input::Key { code, pressed: false }),
                }
            }
            Event::Move { x, y, raw } => {
                self.moved = true;
                let mut all: Vec<Do> = self.motion((x, y), raw).into_iter().collect();
                let old = self.pointer();
                let new = self.move_to((self.at.0 + x, self.at.1 + y));
                if new != old {
                    all.push(Do::Send(new));
                }
                all
            }
            Event::MoveTo { x, y } => {
                self.moved = true;
                let to = self.on_main(x, y);
                let by = self.place.replace(to).map(|from| (to.0 - from.0, to.1 - from.1));
                let mut all: Vec<Do> = by.and_then(|by| self.motion(by, by)).into_iter().collect();
                let new = self.move_to(to);
                all.push(Do::Send(new));
                all
            }
            Event::Button { button, pressed } => {
                let held = self.buttons.iter().position(|b| *b == button);
                match held {
                    Some(i) if !pressed => drop(self.buttons.swap_remove(i)),
                    None if pressed => self.buttons.push(button),
                    _ => return vec![],
                }
                send(Input::Button { button, pressed })
            }
            Event::Scroll { x, y } => {
                let all = (self.rest.0 + x, self.rest.1 + y);
                self.rest = (all.0.fract(), all.1.fract());
                match (all.0 as i32, all.1 as i32) {
                    (0, 0) => vec![],
                    (x, y) => send(Input::Scroll { x, y }),
                }
            }
            Event::Began { .. } | Event::Went { .. } | Event::Ended { .. } if !self.gestures => vec![],
            Event::Began { touch, fingers } => send(Input::Gesture(Gesture::Begin { touch, fingers })),
            Event::Went { x, y, raw, pinch } => {
                let whole = |v: f64| (v * WHOLE as f64).round();
                let turn = pinch
                    .map(|(scale, angle)| Gesture::Turn { scale: whole(scale) as u32, angle: whole(angle) as i32 });
                let all = turn.into_iter().chain([Gesture::Move(finely((x, y), raw))]);
                all.map(|g| Do::Send(Input::Gesture(g))).collect()
            }
            Event::Ended { cancelled } => send(Input::Gesture(Gesture::End { cancelled })),
            Event::Away => {
                self.away = true;
                self.keys.clear();
                self.rest = (0.0, 0.0);
                let up = std::mem::take(&mut self.buttons).into_iter();
                let mut all: Vec<Do> = up.map(|button| Do::Send(Input::Button { button, pressed: false })).collect();
                all.extend([Do::Send(Input::KeysAway), Do::Send(Input::PointerAway)]);
                all
            }
            Event::Back => {
                self.away = false;
                send(self.pointer())
            }
            Event::Screen => vec![],
        }
    }
}

/// The compositor's memory.
struct Memory {
    number: u32,
    size: (u32, u32),
    pixels: SharedMemory,
}

/// A monitor that shows a part of the desktop.
struct View {
    /// Which one the console says it is.
    number: usize,
    area: Area,
    /// The canvas that can be seen, and the one that is about to be.
    front: Option<usize>,
    coming: Option<usize>,
}

fn real(m: &Found) -> Real<'_> {
    (&m.name, m.size)
}

fn answer(call: &Call, console: &mut Console, arrangement: &mut Arrangement) -> std::result::Result<Value, String> {
    if !call.granted("layer") {
        return Err("needs the layer grant".into());
    }
    match call.member.as_str() {
        "monitors" => {}
        "arrange" => {
            let new = arrangement.change(&call.body)?;
            new.save().map_err(|e| format!("can't save where the monitors are: {e}"))?;
            *arrangement = new;
            console.set_off(arrangement.off()).map_err(|e| e.to_string())?;
        }
        m => return Err(format!("screen has no method {m}")),
    }
    Ok(arrangement.list(&console.found().iter().map(real).collect::<Vec<_>>()))
}

fn run() -> Result<()> {
    let mut bus = Bus::connect()?;
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let draw_pointer = args.iter().position(|a| a == "--draw-pointer").map(|i| args.remove(i)).is_some();
    let device = args.pop_if(|a| a.starts_with('/'));
    let mut arrangement = Arrangement::load();
    let mut console = Console::open(args, arrangement.off())?;
    let (last, handles) = bus.call("compositor", "connect-screen", map([]), &[])?;
    let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no channel"))?;
    let channel = Channel::from_handle(handle);
    let send = |input: Input| channel.send(&encode(&input), &[]);

    let mut devices = Devices::default();
    let answer_has = |key: &str| last.get(key).and_then(Value::bool) == Some(true);
    let last = |key: &str| last.get(key).and_then(Value::int);
    if let (Some(x), Some(y)) = (last("x"), last("y")) {
        devices.start_at(x as f64, y as f64);
    }
    if answer_has("holds") {
        devices.holds = true;
        send(Input::MovesPointer)?;
    }
    devices.gestures = answer_has("gestures");
    let mut memory: Option<Memory> = None;
    let mut own_pointer = !draw_pointer;
    let offer = |console: &Console, own: bool| {
        send(Input::OwnPointer { largest: if own { console.largest_pointer() } else { 0 } })
    };
    // Frames that nobody has seen yet, and the first time everything is there.
    let mut waiting: Vec<(u32, u32)> = vec![];
    let mut is_ready = false;

    let device = device.map_or_else(|| console.render_device(), |d| RenderDevice::at(Path::new(&d)));
    let mut card = match device.and_then(|d| Card::new(d, true)) {
        Ok(c) => {
            eprintln!("screen: draws with the graphics card: {}", c.name());
            send(Input::Compose { scenes: true })?;
            Some(c)
        }
        Err(e) => {
            eprintln!("screen: draws without the graphics card: {e}");
            None
        }
    };
    let lose = |card: &mut Option<Card>, why: Error| {
        eprintln!("screen: draws without the graphics card from now on: {why}");
        *card = None;
        send(Input::Compose { scenes: false })
    };
    let mut views: Vec<View> = vec![];
    let mut is_moved = false;
    // The monitors may be others, or elsewhere.
    let mut is_arranged = false;
    loop {
        // First, since everything else can take longer.
        if std::mem::take(&mut is_moved) {
            if let Err(e) = console.move_pointer(devices.place()) {
                eprintln!("screen: the graphics card doesn't move the pointer: {e}");
                own_pointer = false;
                let _ = console.set_pointer(None);
                offer(&console, own_pointer)?;
            }
        }
        if !std::mem::replace(&mut is_arranged, true) {
            let monitors = console.monitors();
            let placed = arrangement.place(&monitors.iter().map(real).collect::<Vec<_>>());
            views = placed.iter().map(|&(number, area)| View { number, area, front: None, coming: None }).collect();
            // Without any, the desktop stays as it was.
            if !views.is_empty() {
                let areas: Vec<Area> = views.iter().map(|v| v.area).collect();
                for (i, v) in views.iter().enumerate() {
                    let id = id_of(&monitors[v.number].name);
                    send(Input::Monitor { id, number: i as u32, count: views.len() as u32, area: v.area })?;
                    // If this fails, moving the pointer will as well.
                    let _ = console.set_place(v.number, (v.area.x as i32, v.area.y as i32));
                }
                send(devices.arrange(Monitors::new(&areas)))?;
                is_moved = true;
                let is_whole = views.iter().all(|v| monitors[v.number].size == (v.area.w, v.area.h));
                let made = card.as_mut().map(|c| match is_whole {
                    true => c.arrange(&areas),
                    false => Err(Error::other("a monitor is too large")),
                });
                if let Some(Err(e)) = made {
                    lose(&mut card, e)?;
                }
            }
            offer(&console, own_pointer)?;
            if is_moved {
                continue;
            }
        }
        while let Some((message, handle, pictures)) = next_whole::<Show>(&channel)? {
            match message {
                Show::Memory { number, width, height } => {
                    let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
                    let pixels = SharedMemory::open(handle, Access::ReadOnly)?;
                    if pixels.words() < width as usize * height as usize * FRAMES as usize {
                        return Err(Error::other("the compositor sent too little memory"));
                    }
                    memory = Some(Memory { number, size: (width, height), pixels });
                }
                Show::Pointer { width, height, hot } => {
                    let look = handle.map(|h| -> Result<Pointer> {
                        let memory = SharedMemory::open(h, Access::ReadOnly)?;
                        let mut pixels = vec![0; memory.words().min((width * height) as usize)];
                        memory.copy_out(0, &mut pixels);
                        Ok(Pointer { width, height, hot, pixels })
                    });
                    let look = look.transpose()?;
                    if let Err(e) = console.set_pointer(look.as_ref().filter(|_| own_pointer)) {
                        eprintln!("screen: the graphics card doesn't show the pointer: {e}");
                        own_pointer = false;
                        let _ = console.set_pointer(None);
                        offer(&console, own_pointer)?;
                    }
                }
                Show::Keep { number, area, by } => {
                    let to = devices.keep(area, by);
                    send(Input::Kept { number })?;
                    to.map(send).transpose()?;
                    is_moved = true;
                }
                // From before it knew that the card draws.
                Show::Locks { on } => {
                    let is_on = |lock| on & lock != 0;
                    console.set_lights(is_on(bwwm::CAPS_LOCK), is_on(bwwm::NUM_LOCK), is_on(bwwm::SCROLL_LOCK));
                }
                Show::Frame { memory, frame } if card.is_some() => send(Input::Done { memory, frame })?,
                Show::Frame { memory, frame } => waiting.push((memory, frame)),
                Show::Scene { number, .. } => card.iter_mut().for_each(|c| c.set_scene(number, &pictures)),
                _ => {
                    if let Some(c) = &mut card {
                        c.buffer(message, handle)?;
                    }
                }
            }
        }
        if let Some(c) = card.as_mut() {
            let mut compose = || -> Result<()> {
                for (i, v) in views.iter_mut().enumerate().filter(|(_, v)| console.can_show(v.number)) {
                    if let Some(new) = v.coming.take() {
                        v.front.replace(new).into_iter().for_each(|old| c.give_back(old));
                    }
                    if let Some(scene) = c.take_drawn(i) {
                        send(Input::Seen { monitor: i as u32, scene })?;
                    }
                }
                // Without a monitor that is ready it waits, and so do apps.
                if views.iter().any(|v| console.can_show(v.number)) {
                    if let Some(scene) = c.take()? {
                        send(Input::Taken { scene })?;
                    }
                }
                for (i, v) in views.iter_mut().enumerate() {
                    if !console.can_show(v.number) {
                        continue;
                    }
                    if let Some(canvas) = c.draw_for(i)? {
                        v.coming = Some(canvas);
                        console.show_drawn(v.number, c.canvases.get(canvas).ok_or(std::io::ErrorKind::Unsupported)?)?;
                        if !std::mem::replace(&mut is_ready, true) {
                            bus.ready()?;
                        }
                    } else if let Some(scene) = c.take_drawn(i) {
                        // It shows that already.
                        send(Input::Seen { monitor: i as u32, scene })?;
                    }
                }
                Ok(())
            };
            if let Err(e) = compose() {
                lose(&mut card, e)?;
            }
        }
        // Only the last one matters. Without a screen it waits, and the
        // compositor stops drawing when it has no more frames.
        if !views.is_empty() && views.iter().all(|v| console.can_show(v.number)) {
            for (i, (number, frame)) in waiting.iter().enumerate() {
                if let Some(m) = memory.as_ref().filter(|m| m.number == *number && i + 1 == waiting.len()) {
                    let (width, height) = (m.size.0 as usize, m.size.1);
                    let first = *frame as usize * width * height as usize;
                    // It may be from before the monitors were elsewhere.
                    let fits = |a: Area| a.x + a.w <= m.size.0 && a.y + a.h <= height;
                    for View { number, area: a, .. } in views.iter().filter(|v| fits(v.area)) {
                        let start = first + a.y as usize * width + a.x as usize;
                        console.show(*number, &m.pixels, start, width, (a.w, a.h))?;
                    }
                }
                send(Input::Done { memory: *number, frame: *frame })?;
            }
            if !waiting.is_empty() && !std::mem::replace(&mut is_ready, true) {
                bus.ready()?;
            }
            waiting.clear();
        }
        if is_moved {
            continue;
        }
        let sources = console.sources()?;
        let mut waits = vec![Wait::read(bus.source()), Wait::read(&channel)];
        waits.extend(sources.iter().map(|s| Wait::read(s)));
        wait(&waits, None)?;
        while let Some(call) = bus.next_call()? {
            let result = answer(&call, &mut console, &mut arrangement);
            is_arranged &= call.member != "arrange" || result.is_err();
            bus.reply(&call, result.map(|v| (v, vec![])))?;
        }
        for event in console.events()? {
            is_moved = true;
            is_arranged &= event != Event::Screen;
            for what in devices.event(event) {
                match what {
                    Do::Send(input) => send(input)?,
                    Do::SwitchTo(number) => console.switch_to(number),
                }
            }
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("screen: {e}");
        if let Err(show) = crash_screen(&format!("{e}")) {
            eprintln!("screen: can't show the failure screen: {show}");
            std::process::exit(1);
        }
    }
}

fn crash_screen(detail: &str) -> Result<()> {
    let mut console = Console::open(vec![], vec![])?;
    let monitors = console.monitors();
    for (i, monitor) in monitors.iter().enumerate() {
        let pixels = render(monitor.size.0, monitor.size.1, "SESSION STOPPED", detail);
        let memory = SharedMemory::create(pixels.len() * 4)?;
        memory.copy_in(0, &pixels);
        console.show(i, &memory, 0, monitor.size.0 as usize, monitor.size)?;
    }
    loop {
        let sources = console.sources()?;
        let waits: Vec<_> = sources.iter().map(|source| Wait::read(source)).collect();
        drop(wait(&waits, None)?);
        let _ = console.events()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> Devices {
        let mut d = Devices::default();
        d.arrange(Monitors::one(1280, 720));
        assert_eq!(d.arrange(Monitors::one(801, 601)), Input::Pointer { x: 400, y: 300 });
        d
    }

    #[test]
    fn starts_again_where_it_was() {
        let mut d = Devices::default();
        d.start_at(30.0, 40.0);
        assert_eq!(d.arrange(Monitors::one(801, 601)), Input::Pointer { x: 30, y: 40 });
    }

    fn key(code: u32, pressed: bool) -> Event {
        Event::Key { code, pressed }
    }

    #[test]
    fn pointer_stays_on_the_screen() {
        let mut d = devices();
        assert_eq!(d.event(Event::Move { x: 0.4, y: 0.0, raw: (0.0, 0.0) }), []);
        assert_eq!(
            d.event(Event::Move { x: 0.7, y: 0.0, raw: (0.0, 0.0) }),
            [Do::Send(Input::Pointer { x: 401, y: 300 })]
        );
        assert_eq!(
            d.event(Event::Move { x: 1e9, y: -1e9, raw: (0.0, 0.0) }),
            [Do::Send(Input::Pointer { x: 800, y: 0 })]
        );
        assert_eq!(d.event(Event::MoveTo { x: 0.5, y: 1.0 }), [Do::Send(Input::Pointer { x: 400, y: 600 })]);
        assert_eq!(d.arrange(Monitors::one(320, 200)), Input::Pointer { x: 319, y: 199 });
    }

    #[test]
    fn stays_where_a_window_holds_it() {
        let mut d = devices();
        d.holds = true;
        let motion = |x, y, raw_x, raw_y| Do::Send(Input::Motion(Motion { x, y, raw_x, raw_y }));
        let at = |x, y| Input::Pointer { x, y };
        let go = |x| Event::Move { x, y: 0.0, raw: (x / 2.0, 0.0) };
        assert_eq!(d.event(go(2.0)), [motion(512, 0, 256, 0), Do::Send(at(402, 300))]);
        // It doesn't move, but the mouse does.
        assert_eq!(d.keep(Area { x: 402, y: 300, w: 1, h: 1 }, (0, 0)), Some(at(402, 300)));
        assert_eq!(d.event(go(8.0)), [motion(2048, 0, 1024, 0)]);
        assert_eq!(d.keep(Area { x: 390, y: 290, w: 20, h: 20 }, (-2, 0)), Some(at(400, 300)));
        assert_eq!(d.event(go(100.0)), [motion(25600, 0, 12800, 0), Do::Send(at(409, 300))]);
        assert_eq!(d.keep(Area::default(), (1, 1)), Some(at(410, 301)));
        // From one place to another is a way, too.
        assert_eq!(d.event(Event::MoveTo { x: 0.0, y: 0.0 }), [Do::Send(at(0, 0))]);
        assert_eq!(d.event(Event::MoveTo { x: 0.01, y: 0.0 }), [motion(2048, 0, 2048, 0), Do::Send(at(8, 0))]);
        d.event(Event::Away);
        assert_eq!(d.keep(Area::default(), (1, 1)), None);
    }

    #[test]
    fn from_monitor_to_monitor() {
        let mut d = Devices::default();
        // The main one is on the right, and larger.
        let areas = [Area { x: 101, y: 0, w: 201, h: 201 }, Area { x: 0, y: 50, w: 101, h: 101 }];
        assert_eq!(d.arrange(Monitors::new(&areas)), Input::Pointer { x: 201, y: 100 });
        assert_eq!(
            d.event(Event::Move { x: -150.5, y: 0.0, raw: (0.0, 0.0) }),
            [Do::Send(Input::Pointer { x: 50, y: 100 })]
        );
        // Not where there is nothing, but on along the edge.
        assert_eq!(
            d.event(Event::Move { x: 10.0, y: -99.0, raw: (0.0, 0.0) }),
            [Do::Send(Input::Pointer { x: 60, y: 50 })]
        );
        assert_eq!(d.event(Event::MoveTo { x: 0.0, y: 1.0 }), [Do::Send(Input::Pointer { x: 101, y: 200 })]);
    }

    #[test]
    fn two_keyboards() {
        let mut d = devices();
        assert_eq!(d.event(key(30, true)).len(), 1);
        assert_eq!(d.event(key(30, true)), []);
        assert_eq!(d.event(key(30, false)), []);
        assert_eq!(d.event(key(30, false)).len(), 1);
        assert_eq!(d.event(key(30, false)), []);
    }

    #[test]
    fn other_sessions() {
        let mut d = devices();
        assert_eq!(d.event(key(61, true)).len(), 1);
        d.event(key(61, false));
        d.event(key(29, true));
        d.event(key(100, true));
        assert_eq!(d.event(key(61, true)), [Do::SwitchTo(3)]);
        assert_eq!(d.event(key(88, true)), [Do::SwitchTo(12)]);
        d.event(Event::Button { button: 1, pressed: true });
        let up = Do::Send(Input::Button { button: 1, pressed: false });
        assert_eq!(d.event(Event::Away), [up, Do::Send(Input::KeysAway), Do::Send(Input::PointerAway)]);
        // Nothing is held any more.
        assert_eq!(d.event(key(61, true)).len(), 1);
        assert!(matches!(d.event(Event::Back)[..], [Do::Send(Input::Pointer { .. })]));
    }

    #[test]
    fn gestures_are_for_compositors_that_know_them() {
        let went = Event::Went { x: 0.5, y: -1.0, raw: (1.0, 0.0), pinch: Some((1.5, -0.25)) };
        let mut d = Devices::default();
        assert_eq!(d.event(went), []);
        d.gestures = true;
        let turn = Gesture::Turn { scale: 3 << 15, angle: -(1 << 14) };
        let by = Gesture::Move(Motion { x: 128, y: -256, raw_x: 256, raw_y: 0 });
        assert_eq!(d.event(went), [turn, by].map(|g| Do::Send(Input::Gesture(g))));
    }

    #[test]
    fn slow_scrolling_adds_up() {
        let mut d = devices();
        assert_eq!(d.event(Event::Scroll { x: 0.0, y: 0.6 }), []);
        assert_eq!(d.event(Event::Scroll { x: 0.0, y: 0.6 }), [Do::Send(Input::Scroll { x: 0, y: 1 })]);
    }
}
