// SPDX-License-Identifier: MIT
//! Layers, their windows, and who gets input. Also the window management
//! policy, which is deliberately small for now: cascade new windows, and
//! raise and focus on click.
use crate::screen::{Rect, Screen};
use bwos::{Handle, SharedMemory, Source};
use bwwm::{Event, Record, Request, Server, Slot, MAX_SIZE, MAX_WINDOWS};
use std::collections::BTreeMap;
use std::rc::Rc;

const MAX_BUFFERS: usize = 256;
const MAX_BUFFER_WORDS: usize = 128 << 20; // 512 MiB per layer
const CASCADE: i32 = 32;

struct Layer {
    name: String,
    server: Server,
    buffers: BTreeMap<u32, Rc<SharedMemory>>,
}

/// Layer number and record index.
type Key = (u32, u32);

pub struct Window {
    key: Key,
    pub rect: Rect,
    pub record: Record,
    buffer: Rc<SharedMemory>,
    presented: Option<u32>,
}

#[derive(Default)]
pub struct Desktop {
    layers: BTreeMap<u32, Layer>,
    next_layer: u32,
    /// Back to front.
    windows: Vec<Window>,
    placed: i32,
    focus: Option<Key>,
    pointer: (i32, i32),
    /// The window a button was pressed on keeps the pointer until all buttons
    /// are released.
    grab: Option<Key>,
    buttons: u32,
    dirty: bool,
}

impl Desktop {
    pub fn add_layer(&mut self, name: &str) -> std::io::Result<Vec<Handle>> {
        let (server, handles) = Server::new()?;
        self.next_layer += 1;
        self.layers.insert(self.next_layer, Layer { name: name.into(), server, buffers: BTreeMap::new() });
        Ok(handles)
    }

    pub fn sources(&self) -> impl Iterator<Item = (u32, &dyn Source)> {
        self.layers.iter().map(|(id, l)| (*id, l.server.source()))
    }

    /// Back to front.
    pub fn windows(&self) -> impl Iterator<Item = (&Window, bool)> {
        self.windows.iter().map(|w| (w, self.focus == Some(w.key)))
    }

    /// Handle what a layer sent, dropping the layer if it breaks the rules.
    pub fn read_layer(&mut self, id: u32, screen: &Screen) {
        if let Err(why) = self.try_read(id, screen) {
            self.drop_layer(id, &why);
        }
    }

    fn try_read(&mut self, id: u32, screen: &Screen) -> Result<(), String> {
        let Some(layer) = self.layers.get_mut(&id) else { return Ok(()) };
        let mut changed = false;
        // A limited number, so a busy layer can't starve the others.
        for _ in 0..64 {
            match layer.server.next_request().map_err(|e| e.to_string())? {
                None => break,
                Some(Request::Commit) => changed = true,
                Some(Request::Detach { buffer }) => {
                    // Windows showing it keep it alive until they change.
                    layer.buffers.remove(&buffer).ok_or("detached an unknown buffer")?;
                }
                Some(Request::Attach { buffer, memory }) => {
                    let total: usize = layer.buffers.values().map(|b| b.words()).sum();
                    if layer.buffers.len() >= MAX_BUFFERS || memory.words() > MAX_BUFFER_WORDS - total {
                        return Err("too many buffers".into());
                    }
                    if layer.buffers.insert(buffer, Rc::new(memory)).is_some() {
                        return Err("attached a buffer twice".into());
                    }
                }
            }
        }
        if changed {
            for i in 0..MAX_WINDOWS as u32 {
                self.update((id, i), screen)?;
            }
        }
        Ok(())
    }

    fn update(&mut self, key: Key, screen: &Screen) -> Result<(), String> {
        let layer = &self.layers[&key.0];
        let known = self.windows.iter().position(|w| w.key == key);
        let record = match layer.server.read(key.1 as usize) {
            Slot::Busy => return Ok(()),
            Slot::Unused => {
                if let Some(i) = known {
                    self.windows.remove(i);
                    self.forget_missing();
                }
                return Ok(());
            }
            Slot::Used(r) => r,
        };
        if known.is_some_and(|i| self.windows[i].record == record) {
            return Ok(());
        }
        let (w, h) = (record.width, record.height);
        if w == 0 || h == 0 || w > MAX_SIZE || h > MAX_SIZE {
            return Err(format!("window size {w}x{h}"));
        }
        let buffer = layer.buffers.get(&record.buffer).ok_or("window shows an unknown buffer")?.clone();
        if buffer.words() < (w * h) as usize {
            return Err("window is larger than its buffer".into());
        }
        self.dirty = true;
        let (w, h) = (w as i32, h as i32);
        if let Some(i) = known {
            let window = &mut self.windows[i];
            (window.rect.w, window.rect.h) = (w, h);
            window.record = record;
            window.buffer = buffer;
            return Ok(());
        }
        let step = self.placed % 8 * CASCADE;
        self.placed += 1;
        let rect = Rect { x: ((screen.w - w) / 2 + step).max(0), y: ((screen.h - h) / 2 + step).max(0), w, h };
        self.windows.push(Window { key, rect, record, buffer, presented: None });
        self.set_focus(Some(key));
        Ok(())
    }

    fn drop_layer(&mut self, id: u32, why: &str) {
        let Some(layer) = self.layers.remove(&id) else { return };
        eprintln!("compositor: dropped layer {}: {why}", layer.name);
        self.windows.retain(|w| w.key.0 != id);
        self.forget_missing();
    }

    /// After windows were removed: move focus and end grabs that point at them.
    fn forget_missing(&mut self) {
        self.dirty = true;
        let exists = |k: &Key| self.windows.iter().any(|w| w.key == *k);
        self.grab = self.grab.filter(exists);
        if !self.focus.as_ref().is_some_and(exists) {
            self.focus = None;
            self.set_focus(self.windows.last().map(|w| w.key));
        }
    }

    /// Queue an event for a window's layer. A layer that stopped reading is
    /// dropped later, by `finish`.
    fn send(&mut self, key: Key, event: Event) {
        if let Some(l) = self.layers.get_mut(&key.0) {
            if !l.server.push(event) {
                self.drop_layer(key.0, "stopped reading events");
            }
        }
    }

    fn set_focus(&mut self, to: Option<Key>) {
        if self.focus == to {
            return;
        }
        let from = std::mem::replace(&mut self.focus, to);
        if let Some(k) = from {
            self.send(k, Event::Focus { window: k.1, focused: false });
        }
        if let Some(k) = to {
            self.send(k, Event::Focus { window: k.1, focused: true });
        }
    }

    /// The window that receives the pointer, and the position inside it.
    fn target(&self) -> Option<(Key, i32, i32)> {
        let (x, y) = self.pointer;
        let hit = |w: &&Window| match self.grab {
            Some(k) => w.key == k,
            None => w.rect.contains(x, y),
        };
        self.windows.iter().rev().find(hit).map(|w| (w.key, x - w.rect.x, y - w.rect.y))
    }

    pub fn move_pointer(&mut self, x: i32, y: i32, screen: &Screen) {
        self.pointer = (x.clamp(0, screen.w - 1), y.clamp(0, screen.h - 1));
        if let Some((k, x, y)) = self.target() {
            self.send(k, Event::PointerMove { window: k.1, x, y });
        }
    }

    pub fn press_button(&mut self, button: u32, pressed: bool) {
        let target = self.target();
        let bit = 1 << (button & 31);
        if pressed {
            self.buttons |= bit;
            if let (None, Some((k, ..))) = (self.grab, target) {
                self.grab = Some(k);
                let i = self.windows.iter().position(|w| w.key == k).unwrap();
                let w = self.windows.remove(i);
                self.windows.push(w);
                self.dirty = true;
                self.set_focus(Some(k));
            }
        } else {
            self.buttons &= !bit;
            if self.buttons == 0 {
                self.grab = None;
            }
        }
        if let Some((k, x, y)) = target {
            self.send(k, Event::Button { window: k.1, button, pressed, x, y });
        }
    }

    pub fn press_key(&mut self, code: u32, pressed: bool) {
        if let Some(k) = self.focus {
            self.send(k, Event::Key { window: k.1, code, pressed });
        }
    }

    /// Ask windows with this title to close. Returns how many there were.
    pub fn close(&mut self, title: &str) -> usize {
        let keys: Vec<Key> = self.windows.iter().filter(|w| w.record.title == title).map(|w| w.key).collect();
        keys.iter().for_each(|k| self.send(*k, Event::Close { window: k.1 }));
        keys.len()
    }

    /// Draw if anything changed, then wake layers that have news.
    pub fn finish(&mut self, screen: &mut Screen) {
        // Telling layers can drop one, which changes the picture again.
        while std::mem::take(&mut self.dirty) {
            screen.draw(&self.windows.iter().map(|w| (w.rect, &*w.buffer)).collect::<Vec<_>>());
            let mut news = Vec::new();
            for w in &mut self.windows {
                if w.presented.replace(w.record.serial) != Some(w.record.serial) {
                    news.push((w.key, w.record.serial));
                }
            }
            for (k, serial) in news {
                self.send(k, Event::Presented { window: k.1, serial });
            }
        }
        self.layers.values_mut().for_each(|l| l.server.flush());
    }
}
