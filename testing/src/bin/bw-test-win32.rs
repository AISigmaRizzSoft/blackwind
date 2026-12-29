// SPDX-License-Identifier: MIT
//! A program with win32 windows, for test scenarios. It does without Wine: what
//! would be win32's part, it plays itself.
//!
//!     bw-test-win32 TITLE [custom]
//!
//! With `custom` it draws its own title bar. A right click opens a menu, D a
//! dialog, and F fills a screen of 320 by 200, as old games do. Escape goes back
//! from each. Typed letters and clicks show as squares.
//! With `ICON` set it has one of its own, and typing changes it.
use bw32::{ex_style, style, Client, Drag, Frame, Held, Keys, Notice, Rect, Request, Show, State, Typed};
use bw32::{STACK_BACK, STACK_FRONT};
use std::collections::BTreeMap;
use std::io::Result;

#[path = "../icon.rs"]
mod icon;

/// What a frame has with win32's usual settings.
const TOP: i32 = 26;
const SIDE: i32 = 4;
const SMALLEST: (i32, i32) = (180, 120);

const MAIN: u32 = 0x10010;
const MENU: u32 = 0x10020;
const DIALOG: u32 = 0x10030;
const GAME: u32 = 0x10040;

struct Window {
    state: State,
    color: u32,
    /// Letters and clicks.
    marks: Vec<u32>,
    dirty: bool,
}

struct Program {
    client: Client,
    custom: bool,
    windows: BTreeMap<u32, Window>,
    screen: Rect,
    work: Rect,
    keys: Keys,
    held: Held,
    accent: Option<char>,
    focus: u32,
    pointer: (i32, i32),
    normal: Rect,
    /// The press that closed the menu has a release too.
    swallow: bool,
    /// How many it had.
    icons: u32,
}

fn clients(window: Rect, custom: bool, maximized: bool) -> Rect {
    match (custom, maximized) {
        (true, false) => window,
        (true, true) => Rect {
            left: window.left + SIDE,
            top: window.top + SIDE,
            right: window.right - SIDE,
            bottom: window.bottom - SIDE,
        },
        _ => Rect {
            left: window.left + SIDE,
            top: window.top + TOP,
            right: window.right - SIDE,
            bottom: window.bottom - SIDE,
        },
    }
}

impl Program {
    fn open(&mut self, window: u32, rect: Rect, owner: u32, style: u32, ex_style: u32, color: u32) -> Result<()> {
        let framed = style & style::CAPTION == style::CAPTION;
        let client = if framed { clients(rect, self.custom, false) } else { rect };
        let (frame_top, frame_side) = if framed { (TOP as u32, SIDE as u32) } else { (0, 0) };
        let style = style | style::VISIBLE;
        let state = State { owner, style, ex_style, window: rect, client, frame_top, frame_side, seen: 0 };
        self.windows.insert(window, Window { state, color, marks: vec![], dirty: true });
        self.client.send(&Request::Window { window, state })
    }

    fn close(&mut self, window: u32) -> Result<()> {
        self.windows.remove(&window);
        self.client.destroy(window)
    }

    fn change(&mut self, window: u32, change: impl FnOnce(&mut State)) -> Result<()> {
        let Some(w) = self.windows.get_mut(&window) else { return Ok(()) };
        change(&mut w.state);
        w.dirty = true;
        self.client.send(&Request::Window { window, state: w.state })
    }

    fn draw(&mut self) -> Result<()> {
        for (id, w) in self.windows.iter_mut().filter(|(_, w)| w.dirty) {
            let (all, c) = (w.state.window, w.state.client.moved(-w.state.window.left, -w.state.window.top));
            let (width, height) = (all.width(), all.height());
            // The frame, which is only seen where the layer leaves it alone.
            let mut pixels = vec![0xc0c0c0; (width * height) as usize];
            let mut fill = |r: Rect, color: u32| {
                let r = r.meet(&c);
                for y in r.top..r.bottom {
                    pixels[(y * width + r.left) as usize..][..r.width().max(0) as usize].fill(color);
                }
            };
            fill(c, w.color);
            if self.custom && *id == MAIN {
                fill(Rect::new(c.left, c.top, c.width(), 30), 0x204060);
                fill(Rect::new(c.right - 30, c.top, 30, 30), 0xe04040);
            }
            // Something at each corner, to see that nothing is cut off.
            for (x, y) in [(c.left, c.top), (c.right - 4, c.top), (c.left, c.bottom - 4), (c.right - 4, c.bottom - 4)] {
                fill(Rect::new(x, y, 4, 4), 0xffcc00);
            }
            for (i, m) in w.marks.iter().enumerate() {
                let (x, y) = (i as i32 % 12, i as i32 / 12);
                fill(Rect::new(c.left + 12 + x * 14, c.top + 40 + y * 14, 10, 10), *m);
            }
            if *id == GAME {
                let (x, y) = (self.pointer.0 - all.left, self.pointer.1 - all.top);
                fill(Rect::new(x - 5, y, 11, 1), 0xffffff);
                fill(Rect::new(x, y - 5, 1, 11), 0xffffff);
            }
            let frame = Frame { pixels: &pixels, width: width as u32, height: height as u32 };
            w.dirty = !self.client.show(*id, frame, Rect::new(0, 0, width, height))?;
        }
        Ok(())
    }

    fn mark(&mut self, window: u32, color: u32) {
        if let Some(w) = self.windows.get_mut(&window) {
            w.marks.push(color);
            w.dirty = true;
        }
    }

    fn focus_on(&mut self, window: u32) -> Result<()> {
        self.focus = window;
        self.client.send(&Request::Foreground { window })
    }

    fn open_dialog(&mut self) -> Result<()> {
        let m = self.windows[&MAIN].state.window;
        let rect = Rect::new(m.left + 40, m.top + 50, 180, 110);
        self.change(MAIN, |s| s.style |= style::DISABLED)?;
        let style = style::POPUP | style::CAPTION | style::SYSMENU;
        self.open(DIALOG, rect, MAIN, style, 0, 0xe8e8f0)?;
        self.client.send(&Request::Title { window: DIALOG, text: "Dialog".into() })?;
        self.focus_on(DIALOG)
    }

    fn open_game(&mut self) -> Result<()> {
        self.client.send(&Request::Mode { width: 320, height: 200 })?;
        self.open(GAME, Rect::new(0, 0, 320, 200), 0, style::POPUP, ex_style::TOPMOST, 0x103010)?;
        self.client.send(&Request::Title { window: GAME, text: "Game".into() })?;
        self.focus_on(GAME)
    }

    fn go_back(&mut self, window: u32) -> Result<()> {
        match window {
            DIALOG => self.change(MAIN, |s| s.style &= !style::DISABLED)?,
            GAME => self.client.send(&Request::Mode { width: 0, height: 0 })?,
            _ => {}
        }
        self.close(window)?;
        self.focus_on(MAIN)
    }

    fn set_icon(&mut self) -> Result<()> {
        if std::env::var_os("ICON").is_some() {
            const SIDE: u32 = 48;
            let premultiply = |p: u32| {
                let (alpha, part) = (p >> 24, |shift: u32| (((p >> shift) & 0xff) * (p >> 24) / 255) << shift);
                alpha << 24 | part(16) | part(8) | part(0)
            };
            let pixels: Vec<u32> = icon::icon(SIDE, self.icons).into_iter().map(premultiply).collect();
            self.client.icon(MAIN, &pixels, (SIDE, SIDE))?;
            self.icons += 1;
        }
        Ok(())
    }

    fn typed(&mut self, c: char) -> Result<()> {
        let window = self.focus;
        self.set_icon()?;
        match c {
            '\u{1b}' if window != MAIN => return self.go_back(window),
            'd' if window == MAIN => return self.open_dialog(),
            'f' if window == MAIN => return self.open_game(),
            // The program itself does what the user can do with the frame.
            'm' => {
                let normal = std::mem::replace(&mut self.normal, self.windows[&MAIN].state.window);
                let (work, custom) = (self.work, self.custom);
                self.change(MAIN, |s| {
                    s.style ^= style::MAXIMIZE;
                    let max = s.style & style::MAXIMIZE != 0;
                    let r =
                        Rect::new(work.left - SIDE, work.top - SIDE, work.width() + 2 * SIDE, work.height() + 2 * SIDE);
                    s.window = if max { r } else { normal };
                    s.client = clients(s.window, custom, max);
                })?;
            }
            'h' => self.change(MAIN, |s| {
                (s.window, s.client) = (s.window.moved(-30, 20), s.client.moved(-30, 20));
            })?,
            'b' => self.client.send(&Request::Stack { window: MAIN, after: STACK_BACK })?,
            't' => self.client.send(&Request::Stack { window: MAIN, after: STACK_FRONT })?,
            c => self.mark(window, (c as u32).wrapping_mul(0x31_71_b5) & 0xffffff),
        }
        Ok(())
    }

    fn button(&mut self, window: u32, button: u32, pressed: bool, x: i32, y: i32) -> Result<()> {
        if self.windows.contains_key(&MENU) {
            // As win32's menus do: every press ends it, inside or not.
            if pressed {
                if window == MENU {
                    self.mark(MAIN, 0xff40a0);
                }
                self.close(MENU)?;
                self.swallow = true;
            }
            return Ok(());
        }
        if !pressed && std::mem::take(&mut self.swallow) {
            return Ok(());
        }
        let Some(s) = self.windows.get(&window).map(|w| w.state) else { return Ok(()) };
        if !pressed || s.style & style::DISABLED != 0 {
            // Seen once for each press, also after dragging.
            self.mark(window, 0x80a0ff);
            return Ok(());
        }
        let c = s.client;
        if self.custom && window == MAIN && y < c.top + 30 {
            if x >= c.right - 30 {
                std::process::exit(0);
            }
            return self.client.send(&Request::Drag { window, how: Drag::Move });
        }
        if self.custom && window == MAIN && (x >= s.window.right - 8 && y >= s.window.bottom - 8) {
            return self.client.send(&Request::Drag { window, how: Drag::Size(bw32::RIGHT | bw32::BOTTOM) });
        }
        if button == 3 && window == MAIN {
            let ex = ex_style::TOPMOST | ex_style::TOOLWINDOW;
            return self.open(MENU, Rect::new(x, y, 120, 200), MAIN, style::POPUP, ex, 0xf8f8f8);
        }
        Ok(())
    }

    fn notice(&mut self, notice: Notice) -> Result<()> {
        match notice {
            Notice::Screen { width, height, work, .. } => {
                (self.screen, self.work) = (Rect::new(0, 0, width as i32, height as i32), work);
            }
            Notice::Keyboard(keys) => self.keys = keys,
            Notice::Focus { window, focused } => self.focus = if focused { window } else { 0 },
            Notice::PointerMove { window, x, y } => {
                self.pointer = (x, y);
                if let Some(w) = self.windows.get_mut(&GAME).filter(|_| window == GAME) {
                    w.dirty = true;
                }
            }
            Notice::Button { window, button, pressed, x, y } => self.button(window, button, pressed, x, y)?,
            Notice::Wheel { window, y, .. } => self.mark(window, if y > 0 { 0x404040 } else { 0xa0a0a0 }),
            Notice::Key { key, pressed, .. } => {
                match key {
                    0xa0 | 0xa1 => self.held.shift = pressed,
                    0xa2 | 0xa3 => self.held.ctrl = pressed,
                    0xa4 | 0xa5 => self.held.alt = pressed,
                    _ => {}
                }
                if pressed && key == 0x1b {
                    self.typed('\u{1b}')?;
                } else if let Some(Typed::Text(t)) =
                    pressed.then(|| self.keys.type_key(key, self.held, &mut self.accent))
                {
                    t.chars().try_for_each(|c| self.typed(c))?;
                }
            }
            Notice::Configure { window, rect, show, count, edges } => {
                let custom = self.custom;
                self.change(window, |s| {
                    let max = show == Show::Maximized;
                    s.style = s.style & !style::MAXIMIZE | if max { style::MAXIMIZE } else { 0 };
                    s.window = rect;
                    // Not smaller than it wants to be.
                    let (w, h) = (rect.width().max(SMALLEST.0), rect.height().max(SMALLEST.1));
                    s.window = Rect::new(rect.left, rect.top, w, h);
                    if edges & bw32::LEFT != 0 {
                        s.window.left = rect.right - w;
                        s.window.right = rect.right;
                    }
                    s.client = clients(s.window, custom, max);
                    s.seen = count;
                })?;
            }
            Notice::Minimize { window, minimized } => self.change(window, |s| {
                s.style = s.style & !style::MINIMIZE | if minimized { style::MINIMIZE } else { 0 };
            })?,
            Notice::Close { window: MAIN } => std::process::exit(0),
            Notice::Close { window } => self.go_back(window)?,
            Notice::Cancel { .. } if self.windows.contains_key(&MENU) => self.close(MENU)?,
            _ => {}
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let title = std::env::args().nth(1).unwrap_or("Test window".into());
    let custom = std::env::args().nth(2).is_some_and(|a| a == "custom");
    let display = std::env::var("WIN32_DISPLAY").map_err(std::io::Error::other)?;
    let client = Client::connect(&display, 0, "bw-test-win32.exe")?;
    let mut p = Program {
        client,
        custom,
        windows: BTreeMap::new(),
        screen: Rect::default(),
        work: Rect::default(),
        keys: Keys::default(),
        held: Held::default(),
        accent: None,
        focus: 0,
        pointer: (0, 0),
        normal: Rect::default(),
        swallow: false,
        icons: 0,
    };
    let boxes = style::MINIMIZEBOX | style::MAXIMIZEBOX;
    let frame = style::CAPTION | style::THICKFRAME | style::SYSMENU | boxes;
    p.open(MAIN, Rect::new(120, 80, 280, 200), 0, frame, 0, 0xffffff)?;
    p.client.send(&Request::Title { window: MAIN, text: title })?;
    p.set_icon()?;
    p.focus_on(MAIN)?;
    loop {
        p.draw()?;
        if let Some((notice, _)) = p.client.next(None)? {
            p.notice(notice)?;
        }
    }
}
