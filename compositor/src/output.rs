// SPDX-License-Identifier: MIT
//! A program that shows the screen somewhere and sends input. See
//! [`bwwm::output`]. Without one, the screen is only in memory.
use crate::desktop::{Desktop, Drawn, Look, Part};
use crate::memory::Memory;
use crate::screen::{Rect, Screen};
use bwos::{Channel, Handle, SharedMemory};
use bwwm::monitors::{are_possible, Monitors};
use bwwm::output::{encode, encode_scene, next, possible, Input, Picture, Show, FRAMES, MAX_PICTURES};
use bwwm::Area;
use std::io::{Error, ErrorKind, Result};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Messages to read before it is the turn of others.
const TURN: usize = 1000;
/// Between frames, which nothing else paces.
const FRAME: Duration = Duration::from_micros(16_667);
/// The program knows how fast the monitor is, so this is only to be safe.
const SCENE: Duration = Duration::from_millis(2);
/// If nobody looks, because the monitor is off for example, apps go on slowly.
const UNSEEN: Duration = Duration::from_secs(1);
/// How long the program may take to copy pictures for us.
const READING: Duration = Duration::from_millis(200);

pub struct Output {
    /// What it knows of [`bwwm::Event::Locks`].
    locks: Option<u32>,
    pub channel: Channel,
    memory: SharedMemory,
    number: u32,
    size: (i32, i32),
    /// Those that the program is just telling us about, with their ids.
    coming: (Vec<Area>, Vec<u32>),
    monitors: Monitors,
    free: Vec<u32>,
    /// Whether the pointer is on it.
    pointer: bool,
    /// The largest pointer that the program shows itself, what it should look like
    /// as far as it knows, and whether that isn't too large.
    largest: u32,
    told: Option<Look>,
    theirs: bool,
    /// See [`Input::MovesPointer`].
    moves: bool,
    /// Where it keeps the pointer.
    room: Area,
    /// The last [`Show::Keep`], and how far the pointer moves with each that it hasn't done yet.
    last_keep: u32,
    moving: Vec<(u32, (i32, i32))>,
    /// The pointer in the last frame.
    drawn: Option<((i32, i32), Look)>,
    /// The last frame isn't what is on the screen now.
    pub old: bool,
    /// While the program puts windows together itself.
    scenes: Option<Scenes>,
}

#[derive(Default)]
struct Scenes {
    last: u32,
    /// Memory that the program has, by number.
    buffers: Vec<(u32, Rc<Memory>)>,
    last_buffer: u32,
    /// The scene that the program hasn't taken yet, and since when.
    sent: Option<(u32, Instant)>,
    /// Pictures that nobody has seen yet.
    waiting: Vec<Waiting>,
    pointer: Option<Pointer>,
    /// What the last one had, and whether another one would have been the same.
    pictures: Vec<Picture>,
    is_same: bool,
}

/// A picture of a window that its app wants to know about.
struct Waiting {
    drawn: Drawn,
    scene: u32,
    /// The monitor that has to show that scene. None if nobody will see a
    /// difference, so that the app just shouldn't be too fast.
    on: Option<u32>,
    since: Instant,
}

impl Waiting {
    fn patience(&self) -> Instant {
        self.since + if self.on.is_some() { UNSEEN } else { FRAME }
    }
}

bw_abi::keep!(struct Output {
    channel, locks, memory, number, size, coming, monitors, free, pointer, largest, told, theirs, drawn, scenes, moves = false,
    room = Area::default(), last_keep = 0, moving = vec![]
} new { old: true });
bw_abi::keep!(struct Scenes { last, buffers, last_buffer, sent, waiting, pointer, pictures, is_same });
bw_abi::keep!(struct Waiting { drawn, scene, on, since });
bw_abi::keep!(struct Pointer { look, memory, size, hot });

/// What to send, with a handle.
type Messages = Vec<(Vec<u8>, Option<Handle>)>;

impl Scenes {
    /// What the program calls this memory. If it doesn't know it yet, that will
    /// be the first thing to say.
    fn number(&mut self, memory: &Rc<Memory>, to_say: &mut Messages) -> Result<u32> {
        if let Some((n, _)) = self.buffers.iter().find(|(_, m)| Rc::ptr_eq(m, memory)) {
            return Ok(*n);
        }
        self.last_buffer = self.last_buffer.wrapping_add(1);
        let number = self.last_buffer;
        to_say.push(match &**memory {
            Memory::Shared(m) => (encode(&Show::Buffer { number }), Some(m.handle()?)),
            Memory::Lent(m, _) => {
                let l = m.layout();
                // It was checked to fit into memory that exists.
                let layout = [l.width, l.height, l.offset, l.stride].map(|v| v as u32);
                (encode(&Show::Lent { number, layout }), Some(m.to_send()?))
            }
        });
        self.buffers.push((number, memory.clone()));
        Ok(number)
    }
}

/// The pointer as memory.
struct Pointer {
    look: Look,
    memory: Rc<Memory>,
    size: (u32, u32),
    hot: (u32, u32),
}

/// Whether a scene is this one, or came before it.
fn is_in(scene: u32, last: u32) -> bool {
    last.wrapping_sub(scene) < 1 << 31
}

fn memory(screen: &Screen) -> Result<SharedMemory> {
    SharedMemory::create((screen.w * screen.h) as usize * 4 * FRAMES as usize)
}

impl Output {
    /// Also returns the program's end.
    pub fn new(screen: &Screen, monitors: &Monitors) -> Result<(Output, Handle)> {
        let (channel, theirs) = Channel::pair()?;
        let mut o = Output {
            channel,
            memory: memory(screen)?,
            number: 0,
            locks: None,
            size: (screen.w, screen.h),
            coming: Default::default(),
            monitors: monitors.clone(),
            free: vec![],
            pointer: false,
            largest: 0,
            told: None,
            theirs: false,
            moves: false,
            room: Area::default(),
            last_keep: 0,
            moving: vec![],
            drawn: None,
            old: true,
            scenes: None,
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
        let mut monitors = None;
        for _ in 0..TURN {
            let Some((input, _)) = next::<Input>(&self.channel)? else { break };
            match input {
                Input::Done { memory, frame } => {
                    if memory == self.number && frame < FRAMES && !self.free.contains(&frame) {
                        self.free.push(frame);
                    }
                }
                Input::Size { width, height } => {
                    let (w, h) = possible(width, height);
                    monitors = Some((vec![Area { x: 0, y: 0, w, h }], vec![0]));
                }
                Input::Monitor { id, number, count, area } => {
                    let (areas, ids) = &mut self.coming;
                    areas.truncate(number as usize);
                    ids.truncate(number as usize);
                    areas.push(area);
                    ids.push(id);
                    if !are_possible(areas) {
                        return Err(Error::new(ErrorKind::InvalidData, "impossible monitors"));
                    }
                    if areas.len() >= count as usize {
                        monitors = Some(std::mem::take(&mut self.coming));
                    }
                }
                Input::Pointer { x, y } => {
                    self.pointer = true;
                    if self.moves {
                        // It said that before it did what we asked for.
                        let still = self.moving.iter().map(|m| m.1).chain([desktop.shifted()]);
                        let (dx, dy) = still.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
                        desktop.move_pointer(x.saturating_add(dx), y.saturating_add(dy));
                    } else {
                        desktop.point_at(x, y, !self.theirs);
                    }
                }
                Input::PointerAway => {
                    self.pointer = false;
                    desktop.pointer_away();
                }
                Input::MovesPointer => self.moves = true,
                Input::Motion(by) => desktop.moved_mouse(by),
                Input::Kept { number } => self.moving.retain(|(n, _)| !is_in(*n, number)),
                Input::Button { button: button @ 1..=3, pressed } => desktop.press_button(button, pressed),
                Input::Button { .. } => {}
                Input::Scroll { x, y } => desktop.scroll(x, y),
                Input::Gesture(what) => desktop.gesture(what),
                Input::Key { code, pressed } => desktop.press_real_key(code, pressed),
                Input::KeysAway => desktop.release_keys(),
                Input::Compose { scenes } => {
                    self.seen(desktop, |_| true);
                    self.scenes = scenes.then(Scenes::default);
                    desktop.set_direct(scenes);
                    self.old = true;
                }
                Input::OwnPointer { largest } => (self.largest, self.told, self.theirs) = (largest, None, false),
                Input::Shown { scene } => {
                    self.taken(scene);
                    self.seen(desktop, |w| is_in(w.scene, scene));
                }
                Input::Taken { scene } => self.taken(scene),
                Input::Seen { monitor, scene } => {
                    self.seen(desktop, |w| w.on == Some(monitor) && is_in(w.scene, scene));
                }
            }
        }
        if let Some((areas, ids)) = monitors {
            let new = Monitors::with_ids(ids.iter().copied().zip(areas));
            let (w, h) = new.around();
            if new != self.monitors {
                // Their numbers may mean others now.
                self.seen(desktop, |_| true);
                self.monitors = new.clone();
            }
            // One that is new shows nothing yet.
            self.old = true;
            if (w, h) != self.size {
                *screen = Screen::new(w, h);
                (self.size, self.memory) = ((w, h), memory(screen)?);
                self.introduce()?;
            }
            // Even if they are the same, these are their ids from now on.
            desktop.set_monitors(new, ids);
        }
        Ok(())
    }

    /// The program has this scene, and can have the next one.
    fn taken(&mut self, scene: u32) {
        if let Some(s) = &mut self.scenes {
            s.sent.take_if(|s| is_in(s.0, scene));
        }
    }

    /// Nobody has to wait for these any more.
    fn seen(&mut self, desktop: &mut Desktop, which: impl Fn(&Waiting) -> bool) {
        let Some(s) = &mut self.scenes else { return };
        let (seen, mut left): (Vec<_>, Vec<_>) = std::mem::take(&mut s.waiting).into_iter().partition(which);
        // One that is older than what can be seen now, on another monitor, is history.
        left.retain(|w| !seen.iter().any(|n| n.drawn.0 == w.drawn.0 && is_in(w.scene, n.scene)));
        s.waiting = left;
        desktop.shown(&seen.into_iter().map(|w| w.drawn).collect::<Vec<_>>());
    }

    pub fn takes_scenes(&self) -> bool {
        self.scenes.is_some()
    }

    /// The least time from one picture to the next.
    pub fn pace(&self) -> Duration {
        if self.scenes.as_ref().is_some_and(|s| !s.is_same) {
            SCENE
        } else {
            FRAME
        }
    }

    /// When to stop waiting for the program to show something.
    pub fn patience(&self) -> Option<Instant> {
        let s = self.scenes.as_ref()?;
        s.waiting.iter().map(Waiting::patience).chain(s.sent.map(|s| s.1 + UNSEEN)).min()
    }

    /// Let apps go on that nobody sees.
    pub fn go_on(&mut self, desktop: &mut Desktop) {
        let now = Instant::now();
        if self.scenes.as_ref().is_some_and(|s| s.waiting.iter().any(|w| w.patience() <= now)) {
            self.seen(desktop, |w| w.patience() <= now);
        }
        let sent = self.scenes.as_mut().and_then(|s| s.sent.as_mut());
        if let Some((_, since)) = sent.filter(|s| s.1 + UNSEEN <= now) {
            *since = now;
            desktop.shown(&desktop.parts().iter().map(|p| p.drawn()).collect::<Vec<_>>());
        }
    }

    /// The pointer, if we have to draw it.
    fn our_pointer(&self, desktop: &Desktop) -> Option<((i32, i32), Look)> {
        (self.pointer && !self.theirs).then(|| desktop.pointer())
    }

    /// A program that shows the pointer itself has to know what it looks like. It
    /// told us where it is.
    pub fn tell_pointer(&mut self, desktop: &Desktop, screen: &mut Screen) -> Result<()> {
        if self.largest == 0 || !self.pointer {
            return Ok(());
        }
        let look = desktop.pointer().1;
        if self.told.as_ref() == Some(&look) {
            return Ok(());
        }
        let ((width, height), hot, pixels) = screen.image(&look);
        self.theirs = *width.max(height) <= self.largest;
        if self.theirs {
            let memory = SharedMemory::create(pixels.len() * 4)?;
            memory.copy_in(0, pixels);
            self.send(Show::Pointer { width: *width, height: *height, hot: *hot }, &[&memory.handle()?])?;
        } else {
            self.send(Show::Pointer { width: 0, height: 0, hot: (0, 0) }, &[])?;
        }
        self.told = Some(look);
        Ok(())
    }

    /// For the lights of the keyboard.
    /// Where the pointer has to stay, and how far windows have moved it.
    pub fn tell_room(&mut self, desktop: &mut Desktop) -> Result<()> {
        let by = desktop.take_shifted();
        if !self.moves {
            return Ok(());
        }
        let area = |r: Rect| Area { x: r.x as u32, y: r.y as u32, w: r.w as u32, h: r.h as u32 };
        let room = desktop.room().map(area).unwrap_or_default();
        if room != self.room || by != (0, 0) {
            (self.room, self.last_keep) = (room, self.last_keep.wrapping_add(1));
            self.send(Show::Keep { number: self.last_keep, area: room, by }, &[])?;
            self.moving.push((self.last_keep, by));
        }
        Ok(())
    }

    pub fn tell_locks(&mut self, on: u32) -> Result<()> {
        if self.locks != Some(on) {
            self.send(Show::Locks { on }, &[])?;
            self.locks = Some(on);
        }
        Ok(())
    }

    /// Whether there is something new to see and a frame to put it in.
    pub fn is_due(&self, desktop: &Desktop) -> bool {
        let can = match &self.scenes {
            Some(s) => s.sent.is_none(),
            None => !self.free.is_empty(),
        };
        let new = self.old || self.takes_scenes() && desktop.needs_drawing();
        can && (new || self.drawn != self.our_pointer(desktop))
    }

    /// Say what goes where, and let the program do the rest.
    pub fn show_scene(&mut self, desktop: &mut Desktop, screen: &mut Screen) -> Result<()> {
        let parts = desktop.scene();
        self.drawn = self.our_pointer(desktop);
        let is_first = std::mem::take(&mut self.old);
        let s = self.scenes.as_mut().unwrap();
        let mut messages: Messages = vec![];

        // Only we have it, so the layer has given it up.
        s.buffers.retain(|(number, memory)| {
            let used = Rc::strong_count(memory) > 1;
            if !used {
                messages.push((encode(&Show::Forget { number: *number }), None));
            }
            used
        });
        let mut pictures = vec![];
        for p in screen.seen(&parts) {
            pictures.push(p.picture(s.number(&p.pixels, &mut messages)?));
        }
        if let Some(((x, y), look)) = &self.drawn {
            if s.pointer.as_ref().is_none_or(|p| p.look != *look) {
                let (size, hot, pixels) = screen.image(look);
                let memory = SharedMemory::create(pixels.len() * 4)?;
                memory.copy_in(0, pixels);
                s.pointer = Some(Pointer {
                    look: look.clone(),
                    memory: Rc::new(Memory::Shared(memory)),
                    size: *size,
                    hot: *hot,
                });
            }
            let Pointer { memory, size, hot, .. } = s.pointer.as_ref().unwrap();
            let (memory, size, hot) = (memory.clone(), *size, *hot);
            let buffer = s.number(&memory, &mut messages)?;
            pictures.push(Picture {
                buffer,
                version: buffer,
                x: x - hot.0 as i32,
                y: y - hot.1 as i32,
                width: size.0,
                height: size.1,
                alpha: true,
                window: 0,
                inlay: false,
                changed: Area { x: 0, y: 0, w: size.0, h: size.1 },
            });
        }
        pictures.drain(..pictures.len().saturating_sub(MAX_PICTURES));
        // Nobody would see a difference. Apps may go on.
        s.is_same = !is_first && pictures == s.pictures;
        let new = parts.iter().filter(|p| !s.waiting.iter().any(|w| w.drawn == p.drawn()));
        if s.is_same {
            desktop.shown(&new.map(|p| p.drawn()).collect::<Vec<_>>());
            return self.say(messages);
        }
        s.last = s.last.wrapping_add(1);
        let now = Instant::now();
        s.sent = Some((s.last, now));
        // Monitors aren't equally fast, so apps go by the one that they are on.
        let differs = |m: &bwwm::monitors::Monitor| {
            let on = |list: &[Picture]| list.iter().filter(|p| p.is_on(m.area)).copied().collect::<Vec<_>>();
            is_first || on(&pictures) != on(&s.pictures)
        };
        let differs: Vec<bool> = self.monitors.all().iter().map(differs).collect();
        let new = new.map(|p| {
            let on = self.monitors.showing((p.rect.x, p.rect.y, p.rect.w, p.rect.h));
            let on = on.filter(|m| differs[*m]).map(|m| m as u32);
            Waiting { drawn: p.drawn(), scene: s.last, on, since: now }
        });
        let new: Vec<_> = new.collect();
        s.waiting.extend(new);
        messages.push((encode_scene(s.last, &pictures), None));
        s.pictures = pictures;
        self.say(messages)
    }

    fn say(&self, messages: Messages) -> Result<()> {
        for (bytes, handle) in messages {
            if !self.channel.try_send(&bytes, &handle.iter().collect::<Vec<_>>())? {
                return Err(Error::new(ErrorKind::TimedOut, "it stopped reading"));
            }
        }
        Ok(())
    }

    /// Let the program copy pictures that we can't read, so that we have them
    /// for a moment. Those that don't work stay black.
    pub fn read_for_us(&mut self, parts: &[&Part]) {
        let Some(s) = &mut self.scenes else { return };
        let (mut messages, mut copies) = (vec![], vec![]);
        for p in parts.iter().filter(|p| p.pixels.is_closed()) {
            let words = (p.rect.w * p.rect.h) as usize;
            let copy = SharedMemory::create((words + 1) * 4).and_then(|m| Ok((m.handle()?, m)));
            let (Ok((handle, copy)), Ok(number)) = (copy, s.number(&p.pixels, &mut messages)) else { continue };
            messages.push((encode(&Show::Read { number }), Some(handle)));
            copies.push((p, copy, words));
        }
        if self.say(messages).is_err() {
            return;
        }
        let end = Instant::now() + READING;
        for (p, copy, words) in copies {
            while copy.load(words) == 0 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
            if copy.load(words) == 1 {
                p.pixels.set_copy(Some(copy));
            }
        }
    }

    pub fn show(&mut self, desktop: &Desktop, screen: &mut Screen) -> Result<()> {
        let Some(frame) = self.free.pop() else { return Ok(()) };
        self.drawn = self.our_pointer(desktop);
        self.old = false;
        screen.copy(&self.memory, frame as usize * (screen.w * screen.h) as usize, self.drawn.as_ref());
        self.send(Show::Frame { memory: self.number, frame }, &[])
    }
}
