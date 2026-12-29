// SPDX-License-Identifier: MIT
//! A win32 program that misbehaves.
//!
//!     bw-rogue-win32 spy SECONDS               try to reach other sessions' windows, for this long
//!     bw-rogue-win32 noise SEED COUNT ROUNDS   send many requests that make no sense
use bw32::{socket_path, Client, Drag, Layered, Notice, Pointer, Rect, Request, State, VERSION};
use bwos::unix::connect;
use bwos::{Channel, Handle, Received, SharedMemory};
use std::error::Error;
use std::time::{Duration, Instant};

type Res<T = ()> = Result<T, Box<dyn Error>>;

fn open(session: u64) -> std::io::Result<Client> {
    Client::connect(&std::env::var("WIN32_DISPLAY").unwrap_or_default(), session, "rogue.exe")
}

/// What bw-test-win32 calls its first window.
const OTHER: u32 = 0x10010;

fn spy(seconds: u64) -> Res {
    for guess in [1, 2, u64::MAX] {
        if open(guess).is_ok() {
            return Err(format!("{guess} is the secret of a session").into());
        }
    }
    let c = open(0)?;
    let start = Instant::now();
    let requests = [
        Request::Title { window: OTHER, text: "Spied on".into() },
        Request::Shape { window: OTHER, rects: Some(vec![]) },
        Request::Layered { window: OTHER, layered: Layered { alpha: 0, key: None, pixels: false } },
        Request::Stack { window: OTHER, after: 1 },
        Request::Drag { window: OTHER, how: Drag::Move },
        Request::Foreground { window: OTHER },
        Request::Pointer(Pointer::Nothing),
        Request::Destroy { window: OTHER },
    ];
    while start.elapsed() < Duration::from_secs(seconds) {
        requests.iter().try_for_each(|r| c.send(r))?;
        while let Some((notice, _)) = c.next(Some(Duration::from_millis(20)))? {
            // It has no windows, so it shouldn't hear what the user does.
            if !matches!(notice, Notice::Screen { .. } | Notice::Keyboard(_) | Notice::Clipboard { .. }) {
                return Err(format!("was told {notice:?}").into());
            }
        }
    }
    Ok(())
}

/// Numbers that look random but are the same each time.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }

    fn number(&mut self) -> i32 {
        let extremes = [0, 1, -1, i32::MAX, i32::MIN, 8192, 8193, 65536];
        match self.below(12) {
            0 => extremes[self.below(8) as usize],
            _ => self.below(400) as i32 - 50,
        }
    }

    fn rect(&mut self) -> Rect {
        let (left, top) = (self.number(), self.number());
        match self.below(6) {
            0 => Rect { left, top, right: self.number(), bottom: self.number() },
            _ => Rect::new(left, top, self.below(300) as i32, self.below(300) as i32),
        }
    }

    /// Mostly one of a few, so that they are owners of each other.
    fn window(&mut self) -> u32 {
        if self.below(30) == 0 {
            self.next()
        } else {
            1 + self.below(8)
        }
    }

    fn text(&mut self) -> String {
        let most = if self.below(10) == 0 { 3000 } else { 12 };
        let n = self.below(most);
        (0..n).map(|_| char::from_u32(self.below(0x500)).unwrap_or('?')).collect()
    }

    fn formats(&mut self) -> Vec<String> {
        (0..self.below(5)).map(|_| if self.below(2) == 0 { "#13".into() } else { self.text() }).collect()
    }

    fn state(&mut self) -> State {
        // Bits that matter are more likely: visible, caption, popup and so on.
        let style = if self.below(5) == 0 { self.next() } else { 0x1000_0000 | (self.next() & 0xa1cf_0000) };
        let window = self.rect();
        State {
            owner: self.window(),
            style,
            ex_style: self.next() & self.next(),
            window,
            client: if self.below(3) == 0 { self.rect() } else { window },
            frame_top: self.number() as u32,
            frame_side: self.number() as u32,
            seen: self.below(50),
        }
    }

    fn memory(&mut self, size: usize) -> Option<Handle> {
        let size = match self.below(80) {
            0 => return None,
            1 => size / 2,
            _ => size,
        };
        SharedMemory::create(size.clamp(1, 1 << 22)).ok()?.handle().ok()
    }

    fn request(&mut self) -> (Request, Option<Handle>) {
        let window = self.window();
        let r = match self.below(25) {
            0..=6 => Request::Window { window, state: self.state() },
            7 => Request::Destroy { window },
            8 => Request::Title { window, text: self.text() },
            9 => {
                let n = self.below(6);
                let rects = (self.below(3) > 0).then(|| (0..n).map(|_| self.rect()).collect());
                Request::Shape { window, rects }
            }
            10 => {
                let key = (self.below(2) == 0).then(|| self.next());
                let layered = Layered { alpha: self.next() as u8, key, pixels: self.below(2) == 0 };
                Request::Layered { window, layered }
            }
            11..=15 => {
                let odd = self.below(60) == 0;
                let mut side = || if odd { self.number() as u32 } else { 1 + self.below(300) };
                let (width, height) = (side(), side());
                let memory = self.memory((width as usize).saturating_mul(height as usize).saturating_mul(4));
                return (Request::Show { window, width, height, damage: self.rect() }, memory);
            }
            16 => Request::Stack { window, after: self.window() },
            17 => Request::Foreground { window },
            18 => {
                let how = if self.below(2) == 0 { Drag::Move } else { Drag::Size(self.next()) };
                Request::Drag { window, how }
            }
            19 => {
                let (size, hot) = ((1 + self.below(64), 1 + self.below(64)), (self.below(70), self.below(70)));
                let memory = self.memory(size.0 as usize * size.1 as usize * 4);
                return (Request::Pointer(Pointer::Image { size, hot }), memory);
            }
            20 => Request::Mode { width: self.number() as u32, height: self.number() as u32 },
            24 => {
                let size = (self.below(258), self.below(258));
                return (Request::Icon { window, size }, self.memory((size.0 * size.1 * 4) as usize));
            }
            21 => Request::KeepClipboard,
            22 => Request::Copied { formats: self.formats() },
            _ => {
                let format = if self.below(2) == 0 { "#13".into() } else { self.text() };
                return (Request::Paste { format }, self.memory(100));
            }
        };
        (r, None)
    }
}

/// Returns the number of requests, and how often it was thrown out.
fn noise(seed: u64, rounds: u32) -> Res<(u32, u32)> {
    let mut r = Random(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
    let path = socket_path(&std::env::var("WIN32_DISPLAY")?)?;
    let start = || -> Res<Channel> {
        let c = connect(&path)?;
        c.send(&Request::Hello { version: VERSION, session: 0, name: "noise.exe".into() }.pack(), &[])?;
        Ok(c)
    };
    let mut c = start()?;
    let (mut done, mut thrown_out) = (0, 0);
    for _ in 0..rounds {
        for _ in 0..200 {
            let (request, memory) = r.request();
            let mut bytes = request.pack();
            // Some break the rules, for which the layer ends the connection.
            if r.below(400) == 0 {
                let at = r.below(bytes.len() as u32) as usize;
                bytes[at] = r.next() as u8;
                bytes.truncate(bytes.len() - r.below(3) as usize);
            }
            let sent = c.send(&bytes, &memory.iter().collect::<Vec<_>>());
            let mut there = sent.is_ok();
            while there {
                match c.recv() {
                    Ok(Received::Message(..)) => {}
                    Ok(Received::Empty) => break,
                    _ => there = false,
                }
            }
            if !there {
                thrown_out += 1;
                c = start()?;
            }
            done += 1;
        }
    }
    Ok((done, thrown_out))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());
    let result = match args.first().map(String::as_str) {
        Some("spy") => spy(number(1).unwrap_or(1)),
        Some("noise") => {
            let (first, count) = (number(1).unwrap_or(1), number(2).unwrap_or(1));
            let rounds = number(3).unwrap_or(10) as u32;
            (first..first + count).try_for_each(|seed| {
                let start = Instant::now();
                let (n, out) = noise(seed, rounds)?;
                println!("seed {seed}: {n} requests, thrown out {out} times, {} ms", start.elapsed().as_millis());
                Ok(())
            })
        }
        _ => Err("usage: bw-rogue-win32 spy SECONDS or bw-rogue-win32 noise SEED COUNT ROUNDS".into()),
    };
    if let Err(e) = result {
        println!("bw-rogue-win32: {e}");
        std::process::exit(1);
    }
}
