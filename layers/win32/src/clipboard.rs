// SPDX-License-Identifier: MIT
//! Copying and pasting between win32 programs and all others.
//!
//! Within a session that is up to the programs, or Wine. One of them keeps the
//! session's clipboard: it says what was copied and hands it out when somebody
//! asks, and gets what comes from elsewhere.
use crate::{formats, Id, Layer};
use bw32::Notice;
use bw_native::{Incoming, Kind, Outgoing, Paste};
use bwos::{Handle, Wait};
use std::rc::Rc;

/// Most of one thing that is pasted.
const MAX_DATA: usize = 256 << 20;
/// Things on their way at the same time.
const MAX_TRANSFERS: usize = 64;

#[derive(Default)]
pub struct Clipboard {
    /// The program that takes care of it.
    keeper: Option<Id>,
    /// What was copied last here, as we have offered it.
    copied: Option<(u32, Vec<String>)>,
}

/// From a program's format to a common one, or the other way around.
struct Transfer {
    from: Incoming,
    to: Handle,
    format: String,
    media: String,
    inward: bool,
}

#[derive(Default)]
pub struct Transfers {
    under_way: Vec<Transfer>,
    outgoing: Outgoing,
    last_source: u32,
    /// What can be pasted now: its number, whose it is if ours, and its formats.
    offered: Option<(u32, u32, Vec<String>)>,
}

bw_abi::keep!(struct Clipboard { keeper, copied });
bw_abi::keep!(struct Transfer { from, to, format, media, inward });
bw_abi::keep!(struct Transfers { under_way, outgoing, last_source, offered });

impl Transfers {
    /// Returns the end to write to.
    fn begin(&mut self, to: Handle, format: &str, media: &str, inward: bool) -> Option<Handle> {
        if self.under_way.len() >= MAX_TRANSFERS {
            return None;
        }
        let (from, end) = Incoming::new(MAX_DATA).ok()?;
        self.under_way.push(Transfer { from, to, format: format.into(), media: media.into(), inward });
        Some(end)
    }

    pub fn go_on(&mut self) {
        let mut i = 0;
        while i < self.under_way.len() {
            if !self.under_way[i].from.go_on() {
                i += 1;
                continue;
            }
            let mut t = self.under_way.swap_remove(i);
            let data = t.from.take();
            let convert = if t.inward { formats::into_win32 } else { formats::from_win32 };
            // Without anything the pipe closes, which says it all.
            if let Some(data) = convert(&t.format, &t.media, data).filter(|d| !d.is_empty()) {
                self.outgoing.send(t.to, Rc::new(data));
            }
        }
        self.outgoing.go_on();
    }

    pub fn waits(&self) -> impl Iterator<Item = Wait<'_>> {
        self.under_way.iter().map(|t| t.from.wait()).chain(self.outgoing.waits())
    }
}

impl Layer {
    pub fn keep_clipboard(&mut self, session: Id, program: Id) {
        self.sessions.get_mut(&session).unwrap().clipboard.keeper = Some(program);
        self.tell_offered();
    }

    pub fn keeper_left(&mut self, session: Id, program: Id) {
        let c = &mut self.sessions.get_mut(&session).unwrap().clipboard;
        if c.keeper == Some(program) {
            c.keeper = None;
            self.withdraw(session);
        }
    }

    fn withdraw(&mut self, session: Id) {
        if let Some((source, _)) = self.sessions.get_mut(&session).unwrap().clipboard.copied.take() {
            let r = self.display.offer(Kind::Copied, source, &[]);
            self.sent(r);
        }
    }

    /// A program copied something.
    pub fn copied(&mut self, session: Id, program: Id, formats: Vec<String>) {
        if self.sessions[&session].clipboard.keeper != Some(program) {
            return;
        }
        let media = formats::to_media(&formats);
        if media.is_empty() {
            return self.withdraw(session);
        }
        self.transfers.last_source = self.transfers.last_source.wrapping_add(1).max(1);
        let source = self.transfers.last_source;
        self.sessions.get_mut(&session).unwrap().clipboard.copied = Some((source, formats));
        // The compositor says no if the user is doing something elsewhere.
        let r = self.display.offer(Kind::Copied, source, &media);
        self.sent(r);
    }

    pub fn cancelled(&mut self, kind: Kind, source: u32) {
        if kind == Kind::Copied {
            for s in self.sessions.values_mut() {
                s.clipboard.copied.take_if(|c| c.0 == source);
            }
        }
    }

    /// Something can be pasted now, or nothing.
    pub fn offered(&mut self, kind: Kind, offer: u32, source: u32) {
        if kind == Kind::Copied {
            let formats = self.display.formats(kind, offer).filter(|_| offer != 0);
            self.transfers.offered = formats.map(|f| (offer, source, f));
            self.settle_focus();
            self.tell_offered();
        }
    }

    /// Tell the session that the user is doing something with.
    pub fn tell_offered(&mut self) {
        let Some(session) = self.input.told.map(|k| k.0) else { return };
        let Some(c) = self.sessions.get(&session).map(|s| &s.clipboard) else { return };
        let own = |source: u32| c.copied.as_ref().is_some_and(|c| c.0 == source);
        let formats = match &self.transfers.offered {
            Some((_, source, _)) if own(*source) => return,
            Some((_, _, media)) => formats::to_win32(media),
            // What was copied here will be there in a moment.
            None if c.copied.is_some() => return,
            None => vec![],
        };
        if let Some(keeper) = c.keeper {
            self.tell(keeper, Notice::Clipboard { formats });
        }
    }

    /// Somebody else wants what a program has copied.
    pub fn wanted(&mut self, p: Paste) {
        let owner =
            self.sessions.values().map(|s| &s.clipboard).find(|c| c.copied.as_ref().is_some_and(|c| c.0 == p.source));
        let Some((keeper, (_, formats))) = owner.and_then(|c| Some((c.keeper?, c.copied.as_ref()?))) else { return };
        let Some(format) = formats::source_for(&p.format, formats) else { return };
        if let Some(end) = self.transfers.begin(p.to, format, &p.format, false) {
            self.tell_with(keeper, Notice::Wanted { format: format.into() }, Some(end));
        }
    }

    /// A program wants something from elsewhere.
    pub fn ask_for(&mut self, session: Id, program: Id, format: &str, to: Option<Handle>) {
        // Only while the user is doing something with it.
        let active = self.input.told.is_some_and(|k| k.0 == session);
        let keeps = self.sessions[&session].clipboard.keeper == Some(program);
        let (Some(to), true) = (to, active && keeps) else { return };
        let Some((offer, media)) = self.transfers.offered.as_ref().map(|o| (o.0, o.2.clone())) else { return };
        let Some(media) = formats::media_for(format, &media) else { return };
        if let Some(end) = self.transfers.begin(to, format, &media, true) {
            let r = self.display.paste(offer, &media, &end);
            self.sent(r);
        }
    }
}
