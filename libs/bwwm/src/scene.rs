// SPDX-License-Identifier: MIT
//! Puts scenes together, for programs that show the screen. See
//! [`Input::Compose`](crate::output::Input::Compose).
use crate::output::{Picture, Show, BACKGROUND, FRAMES};
use bwos::gpu::RenderDevice;
use bwos::paint::{self, Canvas, Painter, Place};
use bwos::{Access, Handle, SharedMemory};
use std::collections::HashMap;
use std::io::{Error, Result};

/// The memory of a window, and what the graphics card has of it.
struct Buffer {
    memory: SharedMemory,
    copy: Option<(paint::Picture, u32)>,
}

pub struct Composer {
    pub painter: Painter,
    buffers: HashMap<u32, Buffer>,
}

impl Composer {
    pub fn new(painter: Painter) -> Composer {
        Composer { painter, buffers: HashMap::new() }
    }

    /// For [`Show::Buffer`](crate::output::Show::Buffer).
    pub fn add(&mut self, number: u32, handle: Option<Handle>) -> Result<()> {
        let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        self.buffers.insert(number, Buffer { memory, copy: None });
        Ok(())
    }

    pub fn forget(&mut self, number: u32) {
        self.buffers.remove(&number);
    }

    /// Draw a scene. The windows' memory isn't needed after this.
    pub fn draw(&mut self, on: &Canvas, scene: &[Picture]) -> Result<()> {
        for p in scene {
            let unknown = || Error::other("the compositor shows memory that it didn't send");
            let b = self.buffers.get_mut(&p.buffer).ok_or_else(unknown)?;
            let size = (p.width, p.height);
            if b.copy.as_ref().is_some_and(|(c, version)| *version == p.version && c.size() == size) {
                continue;
            }
            let copy = match b.copy.take().filter(|(c, _)| c.size() == size) {
                Some((c, _)) => c,
                None => self.painter.empty(size)?,
            };
            self.painter.fill(&copy, &b.memory)?;
            b.copy = Some((copy, p.version));
        }
        let pictures = scene.iter().filter_map(|p| {
            let place = Place { x: p.x, y: p.y, width: p.width, height: p.height };
            Some((&self.buffers.get(&p.buffer)?.copy.as_ref()?.0, place, p.alpha))
        });
        self.painter.draw(on, BACKGROUND, pictures)
    }
}

/// The graphics card, with several canvases that take turns.
pub struct Card {
    composer: Composer,
    for_monitor: bool,
    pub canvases: Vec<Canvas>,
    /// Those that are still being shown.
    pub busy: Vec<bool>,
    /// What to draw next.
    pub scene: Option<(u32, Vec<Picture>)>,
    /// The scene that was drawn, until it can be seen.
    pub drawn: Option<u32>,
}

impl Card {
    /// It has one small canvas at first, to try things with. If it is for a
    /// monitor, that can show the canvases.
    pub fn new(device: RenderDevice, for_monitor: bool) -> Result<Card> {
        let painter = Painter::new(device)?;
        let canvases = vec![painter.canvas((64, 64), for_monitor)?];
        let composer = Composer::new(painter);
        Ok(Card { composer, for_monitor, canvases, busy: vec![], scene: None, drawn: None })
    }

    pub fn name(&self) -> String {
        self.composer.painter.name()
    }

    /// Something new to draw on. What was drawn before is gone.
    pub fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        self.canvases.clear();
        self.busy = vec![false; FRAMES as usize];
        for _ in 0..FRAMES {
            self.canvases.push(self.composer.painter.canvas(size, self.for_monitor)?);
        }
        Ok(())
    }

    pub fn buffer(&mut self, show: Show, handle: Option<Handle>) -> Result<()> {
        match show {
            Show::Buffer { number } => self.composer.add(number, handle)?,
            Show::Forget { number } => self.composer.forget(number),
            _ => {}
        }
        Ok(())
    }

    /// Draw the next scene, if there is one and room for it. Returns where.
    pub fn draw(&mut self) -> Result<Option<usize>> {
        let Some(free) = self.busy.iter().position(|b| !b) else { return Ok(None) };
        let Some((number, pictures)) = self.scene.take() else { return Ok(None) };
        self.composer.draw(&self.canvases[free], &pictures)?;
        (self.busy[free], self.drawn) = (true, Some(number));
        Ok(Some(free))
    }
}
