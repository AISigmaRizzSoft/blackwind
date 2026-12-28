// SPDX-License-Identifier: MIT
//! Shows the pointer itself, like bw-screen does if the graphics card can, but
//! nowhere. Then moving it must not lead to a new picture. If the pointer is too
//! large for that, it has to be in the picture. Both are tried with whole frames
//! and with scenes.
use bwbus::{map, Bus, Value};
use bwos::{wait, Access, Channel, SharedMemory, Wait};
use bwwm::output::{encode, next_whole, Input, Picture, Show, FRAMES};
use std::error::Error;
use std::time::Duration;

type Res<T = ()> = Result<T, Box<dyn Error>>;

/// What came since the last time.
#[derive(Default)]
struct Seen {
    /// Size, point, and whether there were pixels.
    pointer: Option<(u32, u32, (u32, u32), bool)>,
    frame: Option<u32>,
    scene: Option<Vec<Picture>>,
}

struct Screen {
    channel: Channel,
    memory: Option<SharedMemory>,
}

impl Screen {
    fn send(&self, input: Input) -> Res {
        Ok(self.channel.send(&encode(&input), &[])?)
    }

    /// Take what comes, until nothing does for a while.
    fn settle(&mut self) -> Res<Seen> {
        let mut seen = Seen::default();
        loop {
            while let Some((message, handle, pictures)) = next_whole::<Show>(&self.channel)? {
                match message {
                    Show::Memory { .. } => {
                        self.memory = Some(SharedMemory::open(handle.ok_or("no memory")?, Access::ReadOnly)?)
                    }
                    Show::Frame { memory, frame } => {
                        seen.frame = Some(frame);
                        self.send(Input::Done { memory, frame })?;
                    }
                    Show::Scene { number, .. } => {
                        seen.scene = Some(pictures);
                        self.send(Input::Shown { scene: number })?;
                    }
                    Show::Pointer { width, height, hot } => {
                        let memory = handle.map(|h| SharedMemory::open(h, Access::ReadOnly)).transpose()?;
                        let mut pixels = vec![0; (width * height) as usize];
                        memory.iter().for_each(|m| m.copy_out(0, &mut pixels));
                        seen.pointer = Some((width, height, hot, pixels.iter().any(|p| *p != 0)));
                    }
                    _ => {}
                }
            }
            if !wait(&[Wait::read(&self.channel)], Some(Duration::from_millis(250)))?[0] {
                return Ok(seen);
            }
        }
    }

    /// It ends in a different place each time. Going back to the left quickly would be a
    /// shake, which makes the pointer larger.
    fn move_around(&self, y: i32) -> Res {
        std::thread::sleep(Duration::from_millis(400));
        self.send(Input::Pointer { x: 100, y })?;
        std::thread::sleep(Duration::from_millis(400));
        (1..50).try_for_each(|i| self.send(Input::Pointer { x: 100 + i, y }))
    }

    /// The frame is what the compositor says that the screen looks like.
    fn check(&self, bus: &mut Bus, frame: u32, pointer: bool) -> Res {
        let args = map([("pointer", Value::Bool(pointer))]);
        let (_, mut handles) = bus.call("compositor", "screenshot", args, &[])?;
        let wanted = SharedMemory::open(handles.remove(0), Access::ReadOnly)?;
        let memory = self.memory.as_ref().ok_or("no memory")?;
        let size = memory.words() / FRAMES as usize;
        let (mut a, mut b) = (vec![0; size], vec![0; size]);
        memory.copy_out(size * frame as usize, &mut a);
        wanted.copy_out(0, &mut b);
        ensure(a == b, "the frame is wrong")
    }
}

fn ensure(ok: bool, what: &str) -> Res {
    if ok {
        Ok(())
    } else {
        Err(what.into())
    }
}

fn has_pointer(pictures: &[Picture]) -> bool {
    pictures.iter().any(|p| p.window == 0)
}

fn run() -> Res {
    let mut bus = Bus::connect()?;
    let (_, mut handles) = bus.call("compositor", "connect-screen", map([]), &[])?;
    let s = &mut Screen { channel: Channel::from_handle(handles.remove(0)), memory: None };

    s.send(Input::OwnPointer { largest: 64 })?;
    s.send(Input::Pointer { x: 100, y: 80 })?;
    let seen = s.settle()?;
    let (w, h, hot, visible) = seen.pointer.ok_or("nobody said what the pointer looks like")?;
    ensure(visible && w <= 64 && h <= 64 && hot.0 < w && hot.1 < h, "the pointer makes no sense")?;
    s.check(&mut bus, seen.frame.ok_or("no first frame")?, false)?;
    s.move_around(100)?;
    let seen = s.settle()?;
    ensure(seen.frame.is_none() && seen.pointer.is_none(), "moving the pointer led to a frame")?;

    s.send(Input::OwnPointer { largest: 8 })?;
    let seen = s.settle()?;
    ensure(seen.pointer == Some((0, 0, (0, 0), false)), "a large pointer isn't taken back")?;
    s.check(&mut bus, seen.frame.ok_or("no frame with the pointer")?, true)?;
    s.move_around(200)?;
    let seen = s.settle()?;
    s.check(&mut bus, seen.frame.ok_or("no frame for a move")?, true)?;

    s.send(Input::Compose { scenes: true })?;
    ensure(has_pointer(&s.settle()?.scene.ok_or("no scene")?), "a scene without the pointer")?;
    s.send(Input::OwnPointer { largest: 64 })?;
    let seen = s.settle()?;
    ensure(seen.pointer.is_some_and(|p| p.3), "nobody said again what the pointer looks like")?;
    ensure(!has_pointer(&seen.scene.ok_or("no other scene")?), "the pointer is there twice")?;
    s.move_around(300)?;
    ensure(s.settle()?.scene.is_none(), "moving the pointer led to a scene")?;
    // As when another session has the screen, and then this one again.
    s.send(Input::PointerAway)?;
    s.send(Input::OwnPointer { largest: 64 })?;
    ensure(s.settle()?.pointer.is_none(), "a pointer that isn't there")?;
    s.send(Input::Pointer { x: 5, y: 5 })?;
    ensure(s.settle()?.pointer.is_some_and(|p| p.3), "no pointer after coming back")?;
    s.send(Input::OwnPointer { largest: 0 })?;
    ensure(has_pointer(&s.settle()?.scene.ok_or("no last scene")?), "nobody draws the pointer")
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}
