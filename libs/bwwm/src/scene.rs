// SPDX-License-Identifier: MIT
//! Puts scenes together, for programs that show the screen. See
//! [`Input::Compose`](crate::output::Input::Compose).
use crate::layout_from;
use crate::output::{Picture, Show, BACKGROUND, FRAMES};
use bwos::gpu::{GraphicsMemory, RenderDevice};
use bwos::paint::{self, Canvas, Painter, Place};
use bwos::{Access, Handle, SharedMemory};
use std::collections::HashMap;
use std::io::{Error, Result};

enum Memory {
    Shared(SharedMemory),
    /// Drawn by the graphics card.
    Lent(GraphicsMemory),
}

/// The memory of a window, and the same for drawing: which version it is, and
/// whether it is a copy.
struct Buffer {
    memory: Memory,
    picture: Option<(paint::Picture, u32, bool)>,
}

pub struct Composer {
    pub painter: Painter,
    buffers: HashMap<u32, Buffer>,
    /// Whether the log says how pictures of apps are drawn.
    said: bool,
}

fn pixels(m: &GraphicsMemory) -> Result<Vec<u32>> {
    let l = m.layout();
    let mut all = vec![0; l.width * l.height];
    m.read(0, all.chunks_exact_mut(l.width).enumerate())?;
    Ok(all)
}

impl Composer {
    pub fn new(painter: Painter) -> Composer {
        Composer { painter, buffers: HashMap::new(), said: false }
    }

    /// For [`Show::Buffer`](crate::output::Show::Buffer).
    pub fn add(&mut self, number: u32, handle: Option<Handle>) -> Result<()> {
        let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
        let memory = Memory::Shared(SharedMemory::open(handle, Access::ReadOnly)?);
        self.buffers.insert(number, Buffer { memory, picture: None });
        Ok(())
    }

    /// For [`Show::Lent`].
    pub fn add_lent(&mut self, number: u32, handle: Option<Handle>, layout: [u32; 4]) -> Result<()> {
        let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
        // The compositor has checked that it is graphics memory.
        let memory = Memory::Lent(self.painter.receive(handle, layout_from(layout))?);
        self.buffers.insert(number, Buffer { memory, picture: None });
        Ok(())
    }

    /// For [`Show::Read`].
    pub fn read(&self, number: u32, handle: Option<Handle>) -> Result<()> {
        let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
        let to = SharedMemory::open(handle, Access::ReadWrite)?;
        let pixels = match self.buffers.get(&number).map(|b| &b.memory) {
            Some(Memory::Lent(m)) => pixels(m).ok(),
            _ => None,
        };
        let end = to.words() - 1;
        let pixels = pixels.filter(|p| p.len() == end);
        if let Some(p) = &pixels {
            to.copy_in(0, p);
        }
        to.store(end, if pixels.is_some() { 1 } else { 2 });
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
            let (picture, is_copy) = match b.picture.take().filter(|(c, ..)| c.size() == size) {
                Some(same) if same.1 == p.version => {
                    b.picture = Some(same);
                    continue;
                }
                Some((picture, _, is_copy)) => (picture, is_copy),
                None => {
                    let borrowed = match &b.memory {
                        Memory::Lent(m) => {
                            let r = self.painter.borrow(m);
                            if !std::mem::replace(&mut self.said, true) {
                                match &r {
                                    Ok(_) => eprintln!("screen: draws from the memory of apps, without copies"),
                                    Err(e) => eprintln!("screen: copies pictures of apps: {e}"),
                                }
                            }
                            r.ok().filter(|c| c.size() == size)
                        }
                        Memory::Shared(_) => None,
                    };
                    match borrowed {
                        Some(picture) => (picture, false),
                        None => (self.painter.empty(size)?, true),
                    }
                }
            };
            match &b.memory {
                Memory::Shared(m) => self.painter.fill(&picture, m)?,
                // An app may have made this in a way that nobody understands.
                // That shouldn't be the end of anything else.
                Memory::Lent(m) if is_copy => {
                    let black = || vec![0xff00_0000; size.0 as usize * size.1 as usize];
                    self.painter.fill_with(&picture, &pixels(m).unwrap_or_else(|_| black()))?;
                }
                Memory::Lent(_) => self.painter.renew(&picture)?,
            }
            b.picture = Some((picture, p.version, is_copy));
        }
        let pictures = scene.iter().filter_map(|p| {
            let place = Place { x: p.x, y: p.y, width: p.width, height: p.height };
            Some((&self.buffers.get(&p.buffer)?.picture.as_ref()?.0, place, p.alpha))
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
            Show::Lent { number, layout } => self.composer.add_lent(number, handle, layout)?,
            Show::Read { number } => self.composer.read(number, handle)?,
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
