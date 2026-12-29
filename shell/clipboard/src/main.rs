// SPDX-License-Identifier: MIT
//! Remembers what was copied.
//!
//!     bw-clipboard
//!
//! It is always there, and has a window only while the user looks at the history. The compositor says when, which needs
//! the `history` grant. Choosing a text or picture puts it on the clipboard again. They are kept only until the program
//! ends. What a password manager marks as secret shows as dots. Delete takes one out of the history.
//! Secrets are gone once the clipboard is cleared, and after half a minute in any case.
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
/// Password managers say this about what shouldn't be seen.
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
    secret: bool,
}

struct Tool {
    bus: Bus,
    display: Display,
    monitors: Monitors,
    history: History,
    popup: Option<Popup>,
    /// What is on its way here, and when to give up.
    coming: Option<Coming>,
    /// What was chosen, its number, and whether it is secret.
    chosen: (u32, Rc<Vec<u8>>, bool),
    outgoing: Outgoing,
    /// Something was dropped from the history.
    dirty: bool,
}

impl Tool {
    /// Something else is on the clipboard now.
    fn copied(&mut self, offer: u32) -> Result<()> {
        self.coming = None;
        let formats = self.display.formats(Kind::Copied, offer).unwrap_or_default();
        let secret = formats.iter().any(|f| f == SECRET);
        // Text wins: what offers both, such as a table, is mostly meant as text.
        let text = TEXT.into_iter().find(|t| formats.iter().any(|f| f == t));
        // Only text can be shown as secret.
        let picture = (!secret && formats.iter().any(|f| f == PICTURE)).then_some(PICTURE);
        let Some(format) = text.or(picture) else { return Ok(()) };
        let is_picture = text.is_none();
        let (data, to) = Incoming::new(if is_picture { MOST_PICTURE } else { MOST_TEXT } + 1)?;
        self.display.paste(offer, format, &to)?;
        self.coming = Some(Coming { data, until: Instant::now() + PATIENCE, is_picture, secret });
        Ok(())
    }

    fn receive(&mut self) {
        let Some(coming) = &mut self.coming else { return };
        if coming.data.go_on() {
            let data = coming.data.take();
            match coming.is_picture {
                true if data.len() <= MOST_PICTURE => self.history.add_picture(data.to_vec()),
                // Some clear the clipboard by copying nothing.
                false if data.is_empty() => self.cleared(),
                false if data.len() <= MOST_TEXT => self.history.add_text(&data, coming.secret),
                _ => {}
            }
            self.coming = None;
        } else if coming.until <= Instant::now() {
            self.coming = None;
        }
    }

    /// A password manager does this once its password shouldn't be around any more.
    fn cleared(&mut self) {
        self.dirty |= self.history.forget_secrets(None);
    }

    /// Forget what is due. What we put on the clipboard ourselves, nobody else can take off it.
    fn expire(&mut self) -> Result<()> {
        if self.history.forget_secrets(Some(Instant::now())) {
            self.dirty = true;
            if self.chosen.2 && !self.chosen.1.is_empty() {
                self.display.offer(Kind::Copied, self.chosen.0, &[])?;
                self.chosen.1 = Rc::default();
            }
        }
        // The list on the screen has to follow.
        if std::mem::take(&mut self.dirty) {
            if let Some(place) = self.popup.as_ref().map(|p| p.place) {
                self.close()?;
                self.open(place, 0)?;
            }
        }
        Ok(())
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
        self.chosen = (self.chosen.0.wrapping_add(1).max(1), entry.data.clone(), entry.secret.is_some());
        let mut formats =
            if entry.picture.is_some() { vec![PICTURE.to_string()] } else { TEXT.map(String::from).to_vec() };
        if entry.secret.is_some() {
            formats.push(SECRET.to_string());
        }
        self.display.offer(Kind::Copied, self.chosen.0, &formats)?;
        self.history.add(entry);
        self.close()
    }

    /// Show the list at this place, with this one of it marked.
    fn open(&mut self, (x, y): (i32, i32), marked: usize) -> Result<()> {
        let (mx, my, w, h) = self.monitors.all()[self.monitors.at(x, y)].place();
        let history = self.history.entries();
        self.popup = Some(Popup::open(&mut self.display, history, (x, y), (mx, my, w, h), marked)?);
        Ok(())
    }

    fn remove(&mut self, at: usize) -> Result<()> {
        let Some(place) = self.popup.as_ref().map(|p| p.place) else { return Ok(()) };
        self.history.remove(at);
        self.close()?;
        self.open(place, at)
    }

    fn event(&mut self, event: Event) -> Result<()> {
        if self.monitors.hear(&event) {
            return self.close();
        }
        match event {
            // The same keys close it again.
            Event::History { .. } if self.popup.is_some() => self.close()?,
            Event::History { x, y } => self.open((x, y), 0)?,
            // Ours don't count: choosing one has moved it up already.
            Event::Offer { kind: Kind::Copied, offer: 0, .. } => {
                self.coming = None;
                self.cleared();
            }
            Event::Offer { kind: Kind::Copied, offer, source: 0 } => self.copied(offer)?,
            Event::Cancelled { kind: Kind::Copied, source } if source == self.chosen.0 => self.chosen.1 = Rc::default(),
            event => {
                let Some(popup) = &mut self.popup else { return Ok(()) };
                match popup.event(event) {
                    popup::Then::Stay => {}
                    popup::Then::Close => self.close()?,
                    popup::Then::Choose(at) => self.choose(at)?,
                    popup::Then::Remove(at) => self.remove(at)?,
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
                    let data = match self.chosen.2 && paste.format == SECRET {
                        true => Rc::new(b"secret".to_vec()),
                        false => self.chosen.1.clone(),
                    };
                    self.outgoing.send(paste.to, data);
                }
            }
            while let Some(call) = self.bus.next_call()? {
                self.bus.reply(&call, Err("no such method".into()))?;
            }
            self.receive();
            self.expire()?;
            if let Some(popup) = &mut self.popup {
                popup.draw(&mut self.display)?;
            }
            let next = self.coming.as_ref().map(|c| c.until).into_iter().chain(self.history.due()).min();
            let time = next.map(|at| at.saturating_duration_since(Instant::now()));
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
        chosen: (0, Rc::default(), false),
        outgoing: Outgoing::default(),
        dirty: false,
    };
    tool.run()
}

fn main() {
    if let Err(e) = start() {
        eprintln!("bw-clipboard: {e}");
        std::process::exit(1);
    }
}
