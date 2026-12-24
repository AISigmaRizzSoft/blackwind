// SPDX-License-Identifier: MIT
//! A program that shows the screen somewhere and sends input. See
//! [`bwwm::output`]. Without one, the screen is only in memory.
use crate::desktop::{Desktop, Look};
use crate::screen::Screen;
use bwos::{Channel, Handle, SharedMemory};
use bwwm::output::{encode, next, possible, Input, Show, FRAMES};
use std::io::{Error, ErrorKind, Result};

/// Messages to read before it is the turn of others.
const TURN: usize = 1000;

pub struct Output {
    pub channel: Channel,
    memory: SharedMemory,
    number: u32,
    size: (i32, i32),
    free: Vec<u32>,
    /// Whether the pointer is on it.
    pointer: bool,
    /// The pointer in the last frame.
    drawn: Option<((i32, i32), Look)>,
    /// The last frame isn't what is on the screen now.
    pub old: bool,
}

fn memory(screen: &Screen) -> Result<SharedMemory> {
    SharedMemory::create((screen.w * screen.h) as usize * 4 * FRAMES as usize)
}

impl Output {
    /// Also returns the program's end.
    pub fn new(screen: &Screen) -> Result<(Output, Handle)> {
        let (channel, theirs) = Channel::pair()?;
        let mut o = Output {
            channel,
            memory: memory(screen)?,
            number: 0,
            size: (screen.w, screen.h),
            free: vec![],
            pointer: false,
            drawn: None,
            old: true,
        };
        o.introduce()?;
        Ok((o, theirs.into_handle()))
    }

    fn send(&self, message: Show, handles: &[&Handle]) -> Result<()> {
        // It has room for all there can be, unless the program is stuck.
        match self.channel.try_send(&encode(&message), handles)? {
            true => Ok(()),
            false => Err(Error::new(ErrorKind::TimedOut, "it stopped reading")),
        }
    }

    fn introduce(&mut self) -> Result<()> {
        self.number += 1;
        self.free = (0..FRAMES).collect();
        self.old = true;
        let (width, height) = (self.size.0 as u32, self.size.1 as u32);
        self.send(Show::Memory { number: self.number, width, height }, &[&self.memory.handle()?])
    }

    /// Do what the program says.
    pub fn read(&mut self, desktop: &mut Desktop, screen: &mut Screen) -> Result<()> {
        // Only the last of several counts.
        let mut size = None;
        for _ in 0..TURN {
            let Some((input, _)) = next::<Input>(&self.channel)? else { break };
            match input {
                Input::Done { memory, frame } => {
                    if memory == self.number && frame < FRAMES && !self.free.contains(&frame) {
                        self.free.push(frame);
                    }
                }
                Input::Size { width, height } => size = Some((width, height)),
                Input::Pointer { x, y } => {
                    self.pointer = true;
                    desktop.move_pointer(x, y, screen);
                }
                Input::PointerAway => {
                    self.pointer = false;
                    desktop.cancel_tap();
                }
                Input::Button { button: button @ 1..=3, pressed } => desktop.press_button(button, pressed),
                Input::Button { .. } => {}
                Input::Scroll { x, y } => desktop.scroll(x, y),
                Input::Key { code, pressed } => desktop.press_key(code, pressed),
                Input::KeysAway => desktop.release_keys(),
            }
        }
        if let Some((w, h)) = size {
            let (w, h) = possible(w, h);
            let (w, h) = (w as i32, h as i32);
            if (w, h) != self.size {
                *screen = Screen::new(w, h);
                desktop.resize(w, h);
                (self.size, self.memory) = ((w, h), memory(screen)?);
                self.introduce()?;
            }
        }
        Ok(())
    }

    /// Whether there is something new to see and a frame to put it in.
    pub fn is_due(&self, desktop: &Desktop) -> bool {
        !self.free.is_empty() && (self.old || self.drawn != self.pointer.then(|| desktop.pointer()))
    }

    pub fn show(&mut self, desktop: &Desktop, screen: &mut Screen) -> Result<()> {
        let Some(frame) = self.free.pop() else { return Ok(()) };
        self.drawn = self.pointer.then(|| desktop.pointer());
        self.old = false;
        screen.copy(&self.memory, frame as usize * (screen.w * screen.h) as usize, self.drawn.as_ref());
        self.send(Show::Frame { memory: self.number, frame }, &[])
    }
}
