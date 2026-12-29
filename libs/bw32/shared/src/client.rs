// SPDX-License-Identifier: MIT
//! A program's end of the connection.
use bwos::unix::connect;
use bwos::{wait, Channel, Handle, Received, SharedMemory, Wait};
use interface::abi::Told;
use interface::{socket_path, Frame, Notice, Pointer, Rect, Request, KNOWS_ICONS, VERSION};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

#[derive(Default)]
struct Window {
    memory: Option<(SharedMemory, u32, u32)>,
    /// The layer hasn't said that it is done with the memory.
    busy: bool,
}

/// Can be used from several threads, but only one may wait for notices.
pub struct Client {
    channel: Channel,
    windows: Mutex<BTreeMap<u32, Window>>,
    pub session: u64,
    /// What the layer said that it knows.
    knows: u32,
}

impl Client {
    /// Connect to the layer called `display`. The session is zero for a new one,
    /// and `name` that of the program.
    pub fn connect(display: &str, session: u64, name: &str) -> Result<Client> {
        let channel = connect(&socket_path(display)?)?;
        let mut client = Client { channel, windows: Mutex::default(), session, knows: 0 };
        client.send(&Request::Hello { version: VERSION, session, name: name.into() })?;
        match client.next(None)? {
            Some((Notice::Welcome { session, knows }, _)) => (client.session, client.knows) = (session, knows),
            _ => return Err(ErrorKind::ConnectionRefused.into()),
        }
        Ok(client)
    }

    pub fn fd(&self) -> i32 {
        bwos::unix::fd_of(&self.channel)
    }

    pub fn send(&self, request: &Request) -> Result<()> {
        self.send_with(request, &[])
    }

    pub fn send_with(&self, request: &Request, handles: &[&Handle]) -> Result<()> {
        self.channel.send(&request.pack(), handles)
    }

    fn windows(&self) -> MutexGuard<'_, BTreeMap<u32, Window>> {
        self.windows.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The next thing the layer says. None if the time is up, and an error if it
    /// is gone.
    pub fn next(&self, time: Option<Duration>) -> Result<Option<(Notice, Option<Handle>)>> {
        loop {
            match self.channel.recv()? {
                Received::Message(bytes, mut handles) => {
                    let Some(notice) = Notice::unpack(&bytes) else { continue };
                    if let Notice::Shown { window } = notice {
                        if let Some(w) = self.windows().get_mut(&window) {
                            w.busy = false;
                        }
                    }
                    return Ok(Some((notice, handles.pop())));
                }
                Received::Empty => {
                    if !wait(&[Wait::read(&self.channel)], time)?[0] {
                        return Ok(None);
                    }
                }
                Received::Closed => return Err(ErrorKind::BrokenPipe.into()),
            }
        }
    }

    /// Show what is new in a window. False if the layer is still busy with the
    /// last one: try again after [`Notice::Shown`], and include this part.
    pub fn show(&self, window: u32, frame: Frame, damage: Rect) -> Result<bool> {
        let Frame { pixels, width, height } = frame;
        let count = width as usize * height as usize;
        if count == 0 || count > 1 << 28 || pixels.len() < count {
            return Err(ErrorKind::InvalidInput.into());
        }
        let mut windows = self.windows();
        let w = windows.entry(window).or_default();
        if w.busy {
            return Ok(false);
        }
        let new = w.memory.as_ref().is_none_or(|m| (m.1, m.2) != (width, height));
        let all = Rect::new(0, 0, width as i32, height as i32);
        let damage = if new { all } else { damage.meet(&all) };
        if damage.is_empty() {
            return Ok(true);
        }
        if new {
            w.memory = Some((SharedMemory::create(count * 4)?, width, height));
        }
        let memory = &w.memory.as_ref().unwrap().0;
        for y in damage.top as usize..damage.bottom as usize {
            let row = y * width as usize;
            let part = row + damage.left as usize..row + damage.right as usize;
            memory.copy_in(part.start, &pixels[part]);
        }
        let request = Request::Show { window, width, height, damage };
        if new {
            self.send_with(&request, &[&memory.handle()?])?;
        } else {
            self.send(&request)?;
        }
        w.busy = true;
        Ok(true)
    }

    pub fn given_session(&self) -> u64 {
        self.session
    }

    pub fn send_bytes(&self, request: &[u8], handles: Vec<i64>) -> Result<()> {
        // SAFETY: the interface crate has them until this returns.
        let handles: Vec<_> = handles.into_iter().map(|n| unsafe { Handle::borrowed(n) }).collect();
        self.channel.send(request, &handles.iter().map(|h| &**h).collect::<Vec<_>>())
    }

    pub fn next_notice(&self, time: Option<Duration>) -> Result<Option<Told>> {
        Ok(self.next(time)?.map(|(notice, handle)| Told::new(&notice, handle)))
    }

    pub fn show_pixels(&self, window: u32, pixels: &[u32], size: (u32, u32), damage: Rect) -> Result<bool> {
        self.show(window, Frame { pixels, width: size.0, height: size.1 }, damage)
    }

    pub fn destroy(&self, window: u32) -> Result<()> {
        self.windows().remove(&window);
        self.send(&Request::Destroy { window })
    }

    /// Change the pointer to a picture of `size.0 * size.1` pixels.
    pub fn point_with(&self, pixels: &[u32], size: (u32, u32), hot: (u32, u32)) -> Result<()> {
        let memory = SharedMemory::create(pixels.len() * 4)?;
        memory.copy_in(0, pixels);
        self.send_with(&Request::Pointer(Pointer::Image { size, hot }), &[&memory.handle()?])
    }
    /// The icon of a window, `size.0 * size.1` pixels, or none. False if the layer is too old for that.
    pub fn icon(&self, window: u32, pixels: &[u32], size: (u32, u32)) -> Result<bool> {
        if self.knows & KNOWS_ICONS == 0 {
            return Ok(false);
        }
        if pixels.is_empty() {
            return self.send(&Request::Icon { window, size: (0, 0) }).map(|()| true);
        }
        let memory = SharedMemory::create(pixels.len() * 4)?;
        memory.copy_in(0, pixels);
        self.send_with(&Request::Icon { window, size }, &[&memory.handle()?]).map(|()| true)
    }
}
