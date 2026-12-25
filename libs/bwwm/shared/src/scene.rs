// SPDX-License-Identifier: MIT
//! Puts scenes together, for programs that show the screen.
use crate::changes::{between, extend, within, Changes};
use bwos::gpu::{GraphicsMemory, RenderDevice};
use bwos::paint::{self, Canvas, Painter, Place};
use bwos::{Access, Handle, SharedMemory};
use interface::output::{Picture, Show, BACKGROUND, FRAMES};
use interface::scene::Shared;
use interface::wire::layout_from;
use interface::Area;
use std::collections::{HashMap, VecDeque};
use std::io::{Error, Result};

enum Memory {
    Shared(SharedMemory),
    /// Drawn by the graphics card.
    Lent(GraphicsMemory),
}

/// Monitors aren't equally fast. One that missed more scenes than this is drawn as a whole.
const REMEMBERED: usize = 32;

/// Memory, and if it is lent the same for drawing: which version it is, and
/// whether it is a copy.
struct Buffer {
    memory: Memory,
    picture: Option<(paint::Picture, u32, bool)>,
}

struct Composer {
    painter: Painter,
    buffers: HashMap<u32, Buffer>,
    /// Copies of the windows' own pixels, with the buffer and version.
    windows: HashMap<u32, (paint::Picture, u32, u32)>,
    /// The last scene, which one that was, and how the last ones differed.
    scene: Vec<Picture>,
    count: u64,
    changes: VecDeque<Changes>,
    /// Whether the log says how pictures of apps are drawn.
    said: bool,
}

/// A place as seen from this part of the screen.
fn from(p: Place, part: Area) -> Place {
    Place { x: p.x - part.x as i32, y: p.y - part.y as i32, ..p }
}

fn pixels(m: &GraphicsMemory) -> Result<Vec<u32>> {
    let l = m.layout();
    let mut all = vec![0; l.width * l.height];
    m.read(0, all.chunks_exact_mut(l.width).enumerate())?;
    Ok(all)
}

impl Composer {
    fn new(painter: Painter) -> Composer {
        Composer {
            painter,
            buffers: HashMap::new(),
            windows: HashMap::new(),
            scene: vec![],
            count: 0,
            changes: VecDeque::new(),
            said: false,
        }
    }

    /// For [`Show::Buffer`].
    fn add(&mut self, number: u32, handle: Option<Handle>) -> Result<()> {
        let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
        let memory = Memory::Shared(SharedMemory::open(handle, Access::ReadOnly)?);
        self.buffers.insert(number, Buffer { memory, picture: None });
        Ok(())
    }

    /// For [`Show::Lent`].
    fn add_lent(&mut self, number: u32, handle: Option<Handle>, layout: [u32; 4]) -> Result<()> {
        let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
        // The compositor has checked that it is graphics memory.
        let memory = Memory::Lent(self.painter.receive(handle, layout_from(layout))?);
        self.buffers.insert(number, Buffer { memory, picture: None });
        Ok(())
    }

    /// For [`Show::Read`].
    fn read(&self, number: u32, handle: Option<Handle>) -> Result<()> {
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

    fn forget(&mut self, number: u32) {
        self.buffers.remove(&number);
    }

    /// Bring our copy of a window up to date.
    fn copy(&mut self, p: &Picture) -> Result<()> {
        let unknown = || Error::other("the compositor shows memory that it didn't send");
        let Memory::Shared(memory) = &self.buffers.get(&p.buffer).ok_or_else(unknown)?.memory else {
            return Err(unknown());
        };
        let old = self.windows.remove(&p.window).filter(|(c, ..)| c.size() == (p.width, p.height));
        let copy = match old {
            Some((copy, buffer, version)) => {
                if p.follows(version) {
                    self.painter.fill_lines(&copy, memory, p.changed.y, p.changed.h)?;
                } else if (buffer, version) != (p.buffer, p.version) {
                    self.painter.fill(&copy, memory)?;
                }
                copy
            }
            None => {
                let copy = self.painter.empty((p.width, p.height))?;
                self.painter.fill(&copy, memory)?;
                copy
            }
        };
        self.windows.insert(p.window, (copy, p.buffer, p.version));
        Ok(())
    }

    /// Take a scene, for drawing it. Memory that isn't from the graphics card isn't needed after this.
    fn take(&mut self, scene: &[Picture]) -> Result<()> {
        for p in scene.iter().filter(|p| !p.inlay) {
            self.copy(p)?;
        }
        for p in scene.iter().filter(|p| p.inlay) {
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
                Memory::Shared(_) => return Err(unknown()),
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
        self.windows.retain(|n, _| scene.iter().any(|p| !p.inlay && p.window == *n));

        self.changes.push_front(between(&self.scene, scene));
        self.changes.truncate(REMEMBERED);
        (self.scene, self.count) = (scene.to_vec(), self.count + 1);
        Ok(())
    }

    /// Draw a part of the scene, or what changed there since the one on the canvas.
    fn draw(&mut self, on: &Canvas, part: Area) -> Result<()> {
        let missed = (self.count - on.shows.get()) as usize;
        let changes = if on.shows.get() == 0 || missed > self.changes.len() {
            Changes::everywhere()
        } else {
            let mut all = Changes::default();
            self.changes.iter().take(missed).for_each(|c| extend(&mut all, c));
            all.places.iter_mut().for_each(|p| *p = from(*p, part));
            all
        };
        let pictures = self.scene.iter().filter(|p| p.is_on(part)).filter_map(|p| {
            let picture = match p.inlay {
                true => &self.buffers.get(&p.buffer)?.picture.as_ref()?.0,
                false => &self.windows.get(&p.window)?.0,
            };
            Some((picture, from(p.place(), part), p.alpha))
        });
        let (width, height) = on.size();
        self.painter.draw(on, BACKGROUND, &within(changes, width, height), pictures)?;
        on.shows.set(self.count);
        Ok(())
    }
}

/// A monitor with several canvases that take turns.
struct View {
    part: Area,
    canvases: Vec<Canvas>,
    /// Those that are still being shown.
    busy: Vec<bool>,
    /// What was drawn last. None at first.
    pictures: Option<Vec<Picture>>,
    /// The number of the last scene that this showed or had nothing new.
    last: Option<u32>,
    /// The same, until it can be seen.
    drawn: Option<u32>,
}

impl View {
    fn room(&self) -> Option<usize> {
        self.busy.iter().position(|b| !b)
    }
}

/// The graphics card.
pub struct Card {
    composer: Composer,
    for_monitor: bool,
    views: Vec<View>,
    /// What to draw next.
    scene: Option<(u32, Vec<Picture>)>,
    /// Memory that no later scene uses. Until then the last one still might.
    forgotten: Vec<u32>,
    /// The number of the one that is being drawn.
    taken: Option<u32>,
}

impl Card {
    pub fn new(device: Option<RenderDevice>, for_monitor: bool) -> Result<Card> {
        let painter = device.map_or_else(Painter::without_card, Painter::new)?;
        let part = Area { x: 0, y: 0, w: 64, h: 64 };
        let canvases = vec![painter.canvas((part.w, part.h), for_monitor)?];
        let first = View { part, canvases, busy: vec![], pictures: None, last: None, drawn: None };
        Ok(Card {
            composer: Composer::new(painter),
            for_monitor,
            views: vec![first],
            scene: None,
            forgotten: vec![],
            taken: None,
        })
    }

    pub fn name(&self) -> String {
        self.composer.painter.name()
    }

    pub fn make_canvases(&mut self, monitors: &[Area]) -> Result<()> {
        self.views.clear();
        for part in monitors.iter().copied() {
            let canvas = |_| self.composer.painter.canvas((part.w, part.h), self.for_monitor);
            let canvases = (0..FRAMES).map(canvas).collect::<Result<_>>()?;
            let busy = vec![false; FRAMES as usize];
            self.views.push(View { part, canvases, busy, pictures: None, last: None, drawn: None });
        }
        Ok(())
    }

    fn find(&self, canvas: usize) -> Option<&Canvas> {
        self.views.iter().flat_map(|v| &v.canvases).nth(canvas)
    }

    pub fn canvas(&self, number: usize) -> Result<Option<Shared>> {
        let memory = self.find(number).and_then(Canvas::memory);
        memory.map(|m| Ok(Shared::new(m.to_send()?, m.layout()))).transpose()
    }

    pub fn set_scene(&mut self, number: u32, pictures: &[Picture]) {
        self.scene = Some((number, pictures.to_vec()));
    }

    pub fn take_scene(&mut self) -> Option<u32> {
        self.scene.take().map(|s| s.0)
    }

    pub fn take_drawn(&mut self, monitor: usize) -> Option<u32> {
        self.views.get_mut(monitor)?.drawn.take()
    }

    pub fn give_back(&mut self, canvas: usize) {
        if let Some(b) = self.views.iter_mut().flat_map(|v| &mut v.busy).nth(canvas) {
            *b = false;
        }
    }

    pub fn pixels(&self, canvas: usize) -> Vec<u32> {
        self.find(canvas).map(Canvas::pixels).unwrap_or_default()
    }

    pub fn buffer(&mut self, show: Show, handle: Option<Handle>) -> Result<()> {
        match show {
            Show::Buffer { number } => self.composer.add(number, handle)?,
            Show::Lent { number, layout } => self.composer.add_lent(number, handle, layout)?,
            Show::Read { number } => self.composer.read(number, handle)?,
            Show::Forget { number } => self.forgotten.push(number),
            _ => {}
        }
        Ok(())
    }

    pub fn take(&mut self) -> Result<Option<u32>> {
        let Some((number, pictures)) = self.scene.take() else { return Ok(None) };
        self.forgotten.drain(..).for_each(|n| self.composer.forget(n));
        self.composer.take(&pictures)?;
        self.taken = Some(number);
        Ok(self.taken)
    }

    pub fn draw(&mut self) -> Result<Option<usize>> {
        let Some(v) = self.views.first_mut().filter(|v| v.room().is_some()) else { return Ok(None) };
        // Whoever sent it waits for it, even if it looks the same.
        (v.pictures, v.last) = (None, None);
        match self.take()? {
            Some(_) => self.draw_for(0),
            None => Ok(None),
        }
    }

    pub fn draw_for(&mut self, monitor: usize) -> Result<Option<usize>> {
        let first = self.views.iter().take(monitor).map(|v| v.canvases.len()).sum::<usize>();
        let (Some(v), Some(_)) = (self.views.get_mut(monitor), self.taken) else { return Ok(None) };
        if v.last == self.taken {
            return Ok(None);
        }
        let pictures: Vec<Picture> = self.composer.scene.iter().filter(|p| p.is_on(v.part)).copied().collect();
        if v.pictures.as_ref() == Some(&pictures) {
            (v.last, v.drawn) = (self.taken, self.taken);
            return Ok(None);
        }
        let Some(free) = v.room() else { return Ok(None) };
        self.composer.draw(&v.canvases[free], v.part)?;
        (v.busy[free], v.pictures) = (true, Some(pictures));
        (v.last, v.drawn) = (self.taken, self.taken);
        Ok(Some(first + free))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window with two buffers, as layers have them.
    struct Window {
        at: Picture,
        buffers: [(u32, SharedMemory); 2],
        pixels: Vec<u32>,
    }

    struct Random(u64);

    impl Random {
        fn next(&mut self, n: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as u32 % n
        }
    }

    fn window(r: &mut Random, number: u32, last: &mut u32) -> Window {
        let (width, height) = (1 + r.next(30), 1 + r.next(30));
        let mut buffer = || {
            *last += 1;
            (*last, SharedMemory::create((width * height * 4) as usize).unwrap())
        };
        let buffers = [buffer(), buffer()];
        let changed = Area { x: 0, y: 0, w: width, h: height };
        let (x, y, alpha) = (r.next(60) as i32 - 15, r.next(60) as i32 - 15, r.next(2) == 0);
        let buffer = buffers[0].0;
        let at = Picture { buffer, version: 0, x, y, width, height, alpha, window: number, inlay: false, changed };
        Window { at, buffers, pixels: vec![0; (width * height) as usize] }
    }

    impl Window {
        /// Paint a part, in the buffer that isn't in front.
        fn paint(&mut self, r: &mut Random) {
            let (w, h) = (self.at.width, self.at.height);
            let (x, y) = (r.next(w), r.next(h));
            let changed = Area { x, y, w: 1 + r.next(w - x), h: 1 + r.next(h - y) };
            let color = [0xff00_0000 | r.next(1 << 24), 0x8040_2010, 0][r.next(3) as usize];
            for line in y..y + changed.h {
                self.pixels[(line * w + x) as usize..][..changed.w as usize].fill(color);
            }
            self.at.version = self.at.version.wrapping_add(1);
            self.at.changed = changed;
            let (number, memory) = &self.buffers[self.at.version as usize % 2];
            memory.copy_in(0, &self.pixels);
            self.at.buffer = *number;
        }
    }

    #[test]
    fn parts_are_as_good_as_everything() {
        let Ok(painter) = Painter::without_card() else { return eprintln!("skipped: no EGL") };
        let (mut often, mut once) = (Composer::new(painter), Composer::new(Painter::without_card().unwrap()));
        let canvases: Vec<Canvas> = (0..3).map(|_| often.painter.canvas((50, 40), false).unwrap()).collect();
        let whole = once.painter.canvas((50, 40), false).unwrap();
        let (mut r, mut last) = (Random(0x2545_f491_4f6c_dd1d), 0);
        let mut windows: Vec<Window> = vec![];
        for round in 0..3000 {
            for _ in 0..1 + r.next(3) {
                let n = windows.len() as u32;
                match r.next(12) {
                    0 | 1 if n < 7 => {
                        let mut w = window(&mut r, 1000 + round * 4 + n, &mut last);
                        for (number, memory) in &w.buffers {
                            often.add(*number, Some(memory.handle().unwrap())).unwrap();
                            once.add(*number, Some(memory.handle().unwrap())).unwrap();
                        }
                        w.paint(&mut r);
                        windows.insert(r.next(n + 1) as usize, w);
                    }
                    2 if n > 0 => {
                        let w = windows.remove(r.next(n) as usize);
                        for (number, _) in w.buffers {
                            often.forget(number);
                            once.forget(number);
                        }
                    }
                    3 if n > 0 => {
                        let w = windows.remove(r.next(n) as usize);
                        windows.push(w);
                    }
                    4 | 5 if n > 0 => {
                        let w = &mut windows[r.next(n) as usize];
                        (w.at.x, w.at.y) = (r.next(60) as i32 - 15, r.next(60) as i32 - 15);
                    }
                    6 if n > 0 => {
                        let w = &mut windows[r.next(n) as usize];
                        w.at.alpha = !w.at.alpha;
                    }
                    7.. if n > 0 => windows[r.next(n) as usize].paint(&mut r),
                    _ => {}
                }
            }
            // Some are hidden now and then, and miss what happens.
            let scene: Vec<Picture> = windows.iter().map(|w| w.at).filter(|_| r.next(8) > 0).collect();
            // They don't take turns evenly either.
            let canvas = r.next(3) as usize;
            often.take(&scene).unwrap();
            // Sometimes nobody draws it.
            if r.next(5) == 0 {
                continue;
            }
            // Each shows its part of the screen.
            let part = Area { x: canvas as u32 * 7, y: canvas as u32 * 3, w: 50, h: 40 };
            let canvas = &canvases[canvas];
            often.draw(canvas, part).unwrap();
            whole.shows.set(0);
            once.windows.clear();
            once.take(&scene).unwrap();
            once.draw(&whole, part).unwrap();
            assert!(canvas.pixels() == whole.pixels(), "round {round}");
        }
    }
}
