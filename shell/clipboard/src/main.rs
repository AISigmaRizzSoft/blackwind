// SPDX-License-Identifier: MIT
//! Remembers what was copied.
//!
//!     bw-clipboard
//!
//! It is always there, and has a window only while the user looks at the history. The compositor says when, which needs
//! the `history` grant. Choosing a text or picture puts it on the clipboard again. They are kept only until the program
//! ends, and nothing that a password manager marks as secret.
mod history;
mod popup;
mod thumbnail;

use bw_native::monitors::Monitors;
use bw_native::{Display, Event, Incoming, Kind, Outgoing};
use bwbus::Bus;
use history::History;
use popup::Popup;
use std::io::{Error, Result};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Names that text goes by.
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
const PICTURE: &str = "image/png";
/// Password managers say this about what shouldn't be remembered.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Longer texts and larger pictures are left out.
const MOST_TEXT: usize = 256 << 10;
const MOST_PICTURE: usize = 32 << 20;
/// How long a program may take to hand over what it has.
const PATIENCE: Duration = Duration::from_secs(5);

struct Coming {
    data: Incoming,
    until: Instant,
    is_picture: bool,
}

struct Tool {
    bus: Bus,
    display: Display,
    monitors: Monitors,
    history: History,
    popup: Option<Popup>,
    /// What is on its way here, and when to give up.
    coming: Option<Coming>,
    /// What was chosen, and its number.
    chosen: (u32, Rc<Vec<u8>>),
    outgoing: Outgoing,
}

impl Tool {
    /// Something else is on the clipboard now.
    fn copied(&mut self, offer: u32) -> Result<()> {
        self.coming = None;
        let formats = self.display.formats(Kind::Copied, offer).unwrap_or_default();
        if formats.iter().any(|f| f == SECRET) {
            return Ok(());
        }
        // Text wins: what offers both, such as a table, is mostly meant as text.
        let text = TEXT.into_iter().find(|t| formats.iter().any(|f| f == t));
        let picture = formats.iter().any(|f| f == PICTURE).then_some(PICTURE);
        let Some(format) = text.or(picture) else { return Ok(()) };
        let is_picture = text.is_none();
        let (data, to) = Incoming::new(if is_picture { MOST_PICTURE } else { MOST_TEXT } + 1)?;
        self.display.paste(offer, format, &to)?;
        self.coming = Some(Coming { data, until: Instant::now() + PATIENCE, is_picture });
        Ok(())
    }

    fn receive(&mut self) {
        let Some(coming) = &mut self.coming else { return };
        if coming.data.go_on() {
            let data = coming.data.take();
            match coming.is_picture {
                true if data.len() <= MOST_PICTURE => self.history.add_picture(data.to_vec()),
                false if data.len() <= MOST_TEXT => self.history.add_text(&data),
                _ => {}
            }
            self.coming = None;
        } else if coming.until <= Instant::now() {
            self.coming = None;
        }
    }

    fn close(&mut self) -> Result<()> {
        match self.popup.take() {
            Some(p) => self.display.destroy(p.window),
            None => Ok(()),
        }
    }

    /// Put this one on the clipboard, while our window still is there.
    fn choose(&mut self, at: usize) -> Result<()> {
        let Some(entry) = self.history.entries().get(at).cloned() else { return Ok(()) };
        self.chosen = (self.chosen.0.wrapping_add(1).max(1), entry.data.clone());
        let formats = if entry.picture.is_some() { vec![PICTURE.to_string()] } else { TEXT.map(String::from).to_vec() };
        self.display.offer(Kind::Copied, self.chosen.0, &formats)?;
        self.history.add(entry);
        self.close()
    }

    fn event(&mut self, event: Event) -> Result<()> {
        if self.monitors.hear(&event) {
            return self.close();
        }
        match event {
            // The same keys close it again.
            Event::History { .. } if self.popup.is_some() => self.close()?,
            Event::History { x, y } => {
                let (mx, my, w, h) = self.monitors.all()[self.monitors.at(x, y)].place();
                self.popup = Some(Popup::open(&mut self.display, self.history.entries(), (x, y), (mx, my, w, h))?);
            }
            // Ours don't count: choosing one has moved it up already.
            Event::Offer { kind: Kind::Copied, offer, source: 0 } if offer != 0 => self.copied(offer)?,
            Event::Cancelled { kind: Kind::Copied, source } if source == self.chosen.0 => self.chosen.1 = Rc::default(),
            event => {
                let Some(popup) = &mut self.popup else { return Ok(()) };
                match popup.event(event) {
                    popup::Then::Stay => {}
                    popup::Then::Close => self.close()?,
                    popup::Then::Choose(at) => self.choose(at)?,
                }
            }
        }
        Ok(())
    }

    fn run(&mut self) -> Result<()> {
        if !self.display.watch_clipboard()? {
            return Err(Error::other("this compositor is too old: log in again"));
        }
        self.bus.ready()?;
        loop {
            self.outgoing.go_on();
            while let Some(event) = self.display.next_event()? {
                self.event(event)?;
            }
            while let Some(paste) = self.display.next_paste() {
                if paste.source == self.chosen.0 {
                    self.outgoing.send(paste.to, self.chosen.1.clone());
                }
            }
            while let Some(call) = self.bus.next_call()? {
                self.bus.reply(&call, Err("no such method".into()))?;
            }
            self.receive();
            if let Some(popup) = &mut self.popup {
                popup.draw(&mut self.display)?;
            }
            let time = self.coming.as_ref().map(|c| c.until.saturating_duration_since(Instant::now()));
            let coming = self.coming.as_ref().map(|c| c.data.wait());
            self.display.wait_with(&self.bus, self.outgoing.waits().chain(coming).collect(), time)?;
        }
    }
}

fn start() -> Result<()> {
    let mut bus = Bus::connect()?;
    let display = Display::open(&mut bus)?;
    let mut tool = Tool {
        bus,
        display,
        monitors: Monitors::default(),
        history: History::default(),
        popup: None,
        coming: None,
        chosen: (0, Rc::default()),
        outgoing: Outgoing::default(),
    };
    tool.run()
}

fn main() {
    if let Err(e) = start() {
        eprintln!("bw-clipboard: {e}");
        std::process::exit(1);
    }
}
