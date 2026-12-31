// SPDX-License-Identifier: MIT
//! A mouse for programs that test what games do with it. It stands in for bw-screen, and shows nothing.
use bwbus::{map, Bus, Value, HAND_OVER, STAYS};
use bwos::{wait, Channel, Wait};
use bwwm::output::{encode, next_whole, Input, Show};
use bwwm::{Area, Gesture, Motion, FINE};
use std::error::Error;
use std::time::Duration;

type Res<T = ()> = Result<T, Box<dyn Error>>;

pub struct Mouse {
    bus: Bus,
    channel: Channel,
    pub at: (i32, i32),
    /// Where it has to stay.
    pub room: Option<Area>,
    /// It only says where the pointer is, like the program for nested sessions and earlier versions of bw-screen.
    simple: bool,
}

impl Mouse {
    pub fn connect() -> Res<Mouse> {
        Self::plug_in(Bus::connect()?, false)
    }

    /// Take it out, and put a simple one in.
    #[allow(dead_code)]
    pub fn exchange(self) -> Res<Mouse> {
        let Mouse { bus, channel, .. } = self;
        drop(channel);
        // Until the compositor has seen that.
        std::thread::sleep(Duration::from_millis(200));
        Self::plug_in(bus, true)
    }

    fn plug_in(mut bus: Bus, simple: bool) -> Res<Mouse> {
        let (body, mut handles) = bus.call("compositor", "connect-screen", map([]), &[])?;
        if body.get("holds").and_then(Value::bool) != Some(true) {
            return Err("the compositor doesn't know who holds the pointer".into());
        }
        if body.get("gestures").and_then(Value::bool) != Some(true) {
            return Err("the compositor doesn't know gestures".into());
        }
        let mouse = Mouse { bus, channel: Channel::from_handle(handles.remove(0)), at: (0, 0), room: None, simple };
        if !simple {
            mouse.send(Input::MovesPointer)?;
        }
        Ok(mouse)
    }

    fn send(&self, input: Input) -> Res {
        Ok(self.channel.send(&encode(&input), &[])?)
    }

    /// Do what the compositor asks for, until nothing comes for a while.
    pub fn settle(&mut self) -> Res {
        while wait(&[Wait::read(&self.channel)], Some(Duration::from_millis(150)))?[0] {
            while let Some((message, ..)) = next_whole::<Show>(&self.channel)? {
                match message {
                    Show::Frame { memory, frame } => self.send(Input::Done { memory, frame })?,
                    Show::Keep { number, area, by } => {
                        self.room = Some(area).filter(|a| a.w > 0);
                        self.at = self.within((self.at.0 + by.0, self.at.1 + by.1));
                        self.send(Input::Kept { number })?;
                        self.send(Input::Pointer { x: self.at.0, y: self.at.1 })?;
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn within(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let Some(r) = self.room else { return (x.clamp(0, 639), y.clamp(0, 399)) };
        let one = |v: i32, from: u32, size: u32| v.clamp(from as i32, (from + size) as i32 - 1);
        (one(x, r.x, r.w), one(y, r.y, r.h))
    }

    /// Without waiting for what comes of it. The hand did half of it, and the rest is acceleration.
    pub fn push(&mut self, x: i32, y: i32) -> Res {
        let motion = Motion { x: x * FINE, y: y * FINE, raw_x: x * FINE / 2, raw_y: y * FINE / 2 };
        if !self.simple {
            self.send(Input::Motion(motion))?;
        }
        let old = self.at;
        self.at = self.within((old.0 + x, old.1 + y));
        if self.at == old {
            return Ok(());
        }
        self.send(Input::Pointer { x: self.at.0, y: self.at.1 })
    }

    /// It is a touchpad as well.
    #[allow(dead_code)]
    pub fn gestures(&mut self, all: &[Gesture]) -> Res {
        all.iter().try_for_each(|g| self.send(Input::Gesture(*g)))?;
        self.settle()
    }

    pub fn go(&mut self, x: i32, y: i32) -> Res {
        self.push(x, y)?;
        self.settle()
    }

    pub fn go_to(&mut self, (x, y): (i32, i32)) -> Res {
        self.go(x - self.at.0, y - self.at.1)
    }

    #[allow(dead_code)]
    fn windows(&mut self) -> Res<Vec<Value>> {
        let (body, _) = self.bus.call("compositor", "windows", map([]), &[])?;
        Ok(body.list().unwrap_or_default().to_vec())
    }

    #[allow(dead_code)]
    /// Bring a window to the front, as the user can without the mouse.
    pub fn choose(&mut self, title: &str) -> Res {
        let all = self.windows()?;
        let window = all.iter().find(|w| w.get("title").and_then(Value::str) == Some(title)).ok_or("no such window")?;
        let id = window.get("id").cloned().ok_or("no id")?;
        self.bus.call("compositor", "control", map([("id", id), ("action", "activate".into())]), &[])?;
        self.settle()
    }

    /// Put a window of a Wayland app there, by the number of the app.
    #[allow(dead_code)]
    pub fn place(&mut self, app: i64, surface: &impl wayland_client::Proxy, (x, y): (i32, i32)) -> Res {
        let surface = i64::from(surface.id().protocol_id());
        for _ in 0..10 {
            let to = map([
                ("app", app.into()),
                ("surface", surface.into()),
                ("x", i64::from(x).into()),
                ("y", i64::from(y).into()),
            ]);
            let (body, _) = self.bus.call("wayland", "place-window", to, &[])?;
            if body.get("there").and_then(Value::bool) == Some(true) {
                return Ok(());
            }
            self.settle()?;
        }
        Err("the window doesn't get there".into())
    }

    /// Let everything go on as the installed version, but not this.
    #[allow(dead_code)]
    pub fn update(&mut self) -> Res {
        self.bus.call("systemb", "update", map([]), &[])?;
        loop {
            wait(&[Wait::read(self.bus.source())], Some(Duration::from_secs(10)))?;
            let Some(call) = self.bus.next_call()? else { continue };
            if call.member == HAND_OVER {
                self.bus.reply(&call, Ok((map([(STAYS, "it is a test".into())]), vec![])))?;
                break;
            }
        }
        // The layer comes after this.
        std::thread::sleep(Duration::from_millis(1500));
        self.settle()
    }
}
