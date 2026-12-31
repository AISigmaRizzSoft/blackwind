// SPDX-License-Identifier: MIT
//! Selections: how X11 apps copy, paste and drag.
//!
//! Between two of them it is a conversation that we only pass on. To the rest of
//! the desktop we are one more app: we ask the owner of a selection what it has
//! and offer that to the compositor, and when somebody else offers something, we
//! own the selection ourselves.
//!
//! What we ask for arrives as properties of a window that nobody else can read.
use crate::server::*;
use bw_abi::{keep, In, Keep, Out, State};
use bw_native::{Incoming, Kind, Outgoing, Paste};
use bwbus::Bus;
use bwos::Handle;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use x11rb_protocol::protocol::xfixes;
use x11rb_protocol::protocol::xproto::*;

/// Most of one thing that is pasted.
const MAX_DATA: usize = 256 << 20;
/// Things being asked for at the same time.
const MAX_TRANSFERS: usize = 64;
const PATIENCE: Duration = Duration::from_secs(30);
/// When to ask again what is on offer, which takes twice as long each time.
const AGAIN: Duration = Duration::from_millis(50);
const MAX_TRIES: u32 = 4;

pub struct Selection {
    /// Zero if it is ours.
    pub client: u32,
    pub window: u32,
    pub since: u32,
}

keep!(struct Selection { client, window, since });

/// A format that others know, and what to ask an app for to get it.
struct Format {
    name: String,
    target: u32,
    /// Has to be made UTF-8 first.
    latin: bool,
}

keep!(struct Format { name, target, latin });

/// Something of an app here that is offered to everybody.
struct Given {
    source: u32,
    formats: Vec<Format>,
}

keep!(struct Given { source, formats });

enum Purpose {
    /// To learn the formats of something that will be offered.
    Offer(Kind),
    /// For somebody else.
    Give { to: Handle, latin: bool },
}

keep!(enum Purpose { Offer(kind), Give { to, latin } });

/// Something we have asked an app for.
struct Request {
    client: u32,
    selection: u32,
    target: u32,
    property: u32,
    purpose: Purpose,
    data: Vec<u8>,
    /// It comes in parts.
    parts: bool,
    since: Instant,
    tries: u32,
}

keep!(struct Request { client, selection, target, property, purpose, data, parts, since, tries });

impl Request {
    fn again_at(&self) -> Option<Instant> {
        let waits = matches!(self.purpose, Purpose::Offer(_)) && !self.parts && self.tries < MAX_TRIES;
        waits.then(|| self.since + AGAIN * ((1 << self.tries) - 1))
    }
}

/// Something that an app has asked for, on its way from another layer.
struct Arrival {
    client: u32,
    question: ConvertSelectionRequest,
    data: Incoming,
    kind: u32,
    latin: bool,
}

impl Keep for Arrival {
    fn write(&self, out: &mut Out) -> State {
        let q = &self.question;
        let question = [q.requestor, q.selection, q.target, q.property, q.time].write(out);
        let rest = [self.client.write(out), self.data.write(out), self.kind.write(out), self.latin.write(out)];
        State::List([question].into_iter().chain(rest).collect())
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        let (question, client, data, kind, latin) = Keep::read(state, from)?;
        let [requestor, selection, target, property, time] = question;
        let question = ConvertSelectionRequest { requestor, selection, target, property, time };
        Ok(Arrival { client, question, data, kind, latin })
    }
}

#[derive(Default)]
pub struct Selections {
    owners: HashMap<u32, Selection>,
    /// Who wants to know about new owners: app, window, selection, which events.
    pub watchers: Vec<(u32, u32, u32, u32)>,
    given: [Option<Given>; 3],
    last_source: u32,
    requests: Vec<Request>,
    last_property: u32,
    /// What other layers offer, by kind.
    offered: [Option<(u32, Vec<String>)>; 3],
    arrivals: Vec<Arrival>,
    pub outgoing: Outgoing,
    /// Apps that aren't in use and want to see what others copied, until [`Server::paste_unseen`].
    unseen: Vec<(u32, ConvertSelectionRequest)>,
}

keep!(
    struct Selections {
        owners, watchers, given, last_source, requests, last_property, offered, arrivals, outgoing
    } new { unseen: vec![] }
);

impl Selections {
    pub fn owner(&self, selection: u32) -> u32 {
        self.owners.get(&selection).map_or(0, |s| s.window)
    }

    pub fn waits(&self) -> impl Iterator<Item = bwos::Wait<'_>> {
        self.arrivals.iter().map(|a| a.data.wait()).chain(self.outgoing.waits())
    }
}

const UTF8: &str = "text/plain;charset=utf-8";
const PLAIN: &str = "text/plain";
/// How password managers mark what shouldn't be seen. Not named like a type, but has to get through.
const SECRET: &str = "x-kde-passwordManagerHint";

fn to_latin(text: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(text).chars().map(|c| u8::try_from(c as u32).unwrap_or(b'?')).collect()
}

fn from_latin(text: &[u8]) -> Vec<u8> {
    text.iter().map(|b| *b as char).collect::<String>().into_bytes()
}

impl Server {
    /// The selection that is this for everybody else.
    fn selection_of(&mut self, kind: Kind) -> u32 {
        self.atom(match kind {
            Kind::Copied => "CLIPBOARD",
            Kind::Selected => "PRIMARY",
            Kind::Dragged => "XdndSelection",
        })
    }

    /// Pasting is for the app that the user is using, and for what was started from it, such as `xclip` in a terminal.
    /// Others need a permission.
    /// Any app may see what it has copied itself: password managers look whether that is still there before they clear
    /// it. Copying is for all.
    fn may_paste(&self, c: u32, selection: u32) -> bool {
        if self.input.active.is_some_and(|top| self.belongs_to(c, Self::owner(top))) {
            return true;
        }
        let Some(copied) = self.selections.owners.get(&selection).map(|s| s.client) else { return false };
        let both = (self.clients.get(&c), self.clients.get(&copied));
        self.belongs_to(c, copied) || matches!(both, (Some(a), Some(b)) if a.has_starter_of(b))
    }

    fn belongs_to(&self, c: u32, owner: u32) -> bool {
        let both = (self.clients.get(&c), self.clients.get(&owner));
        c == owner || matches!(both, (Some(a), Some(b)) if a.is_same_app(b) || a.is_from(b))
    }

    /// Whether an app has to wait for its turn with a selection.
    fn is_shared(&mut self, selection: u32) -> Option<Kind> {
        [Kind::Copied, Kind::Selected].into_iter().find(|k| self.selection_of(*k) == selection)
    }

    /// Own a selection for good.
    pub fn keep_selection(&mut self, name: &str) {
        let (selection, since) = (self.atom(name), self.time());
        self.selections.owners.insert(selection, Selection { client: 0, window: MANAGER, since });
    }

    /// `kind` is 0 for a new owner, 1 if the window is gone, 2 if the app is.
    fn announce_selection(&mut self, selection: u32, kind: u8) {
        let owner = self.selections.owners.get(&selection);
        let (owner, since) = owner.map_or((0, self.time()), |s| (s.window, s.since));
        let time = self.time();
        for (c, window, atom, mask) in self.selections.watchers.clone() {
            if atom == selection && mask & 1 << kind != 0 {
                let e = xfixes::SelectionNotifyEvent {
                    response_type: XFIXES.event,
                    subtype: kind.into(),
                    sequence: 0,
                    window,
                    owner,
                    selection,
                    timestamp: time,
                    selection_timestamp: since,
                };
                self.event(c, e);
            }
        }
    }

    fn drop_selection(&mut self, selection: u32, kind: u8) {
        if self.selections.owners.remove(&selection).is_some() {
            self.announce_selection(selection, kind);
            self.take_back(selection);
        }
    }

    /// An app or its window is gone.
    pub fn drop_selections(&mut self, which: impl Fn(&Selection) -> bool, kind: u8) {
        let gone: Vec<u32> = self.selections.owners.iter().filter(|(_, s)| which(s)).map(|(a, _)| *a).collect();
        gone.into_iter().for_each(|a| self.drop_selection(a, kind));
    }

    pub fn forget_transfers(&mut self, c: u32) {
        self.selections.watchers.retain(|w| w.0 != c);
        self.selections.requests.retain(|r| r.client != c);
        self.selections.arrivals.retain(|a| a.client != c);
        self.selections.unseen.retain(|u| u.0 != c);
    }

    /// Tell an owner that it isn't any more.
    fn clear_owner(&mut self, selection: u32, time: u32) {
        if let Some((client, owner)) = self.selections.owners.get(&selection).map(|o| (o.client, o.window)) {
            let e = SelectionClearEvent { response_type: SELECTION_CLEAR_EVENT, sequence: 0, time, owner, selection };
            self.event(client, e);
        }
    }

    pub fn set_selection(&mut self, c: u32, r: SetSelectionOwnerRequest) -> Res {
        self.check_atom(r.selection)?;
        if r.owner != 0 {
            self.window(r.owner)?;
        }
        let shared = self.is_shared(r.selection);
        let now = self.time();
        let since = if r.time == 0 { now } else { r.time };
        // Too late, or from the future. Time wraps around.
        let after = |a: u32, b: u32| a.wrapping_sub(b) as i32 > 0;
        // Some are ours for good. What was dragged here is not.
        let drags = r.selection == self.selection_of(Kind::Dragged);
        let old = self.selections.owners.get(&r.selection);
        let ours = |o: &Selection| o.client == 0 && shared.is_none() && !drags;
        if after(since, now) || old.is_some_and(|o| after(o.since, since) || ours(o)) {
            return Ok(());
        }
        if old.is_some_and(|o| o.client != c || r.owner == 0) {
            self.clear_owner(r.selection, since);
        }
        if r.owner == 0 {
            self.selections.owners.remove(&r.selection);
            self.take_back(r.selection);
        } else {
            self.selections.owners.insert(r.selection, Selection { client: c, window: r.owner, since });
        }
        self.announce_selection(r.selection, 0);
        if r.owner != 0 && drags {
            self.selections.offered[Kind::Dragged as usize] = None;
            self.drag_begins(c, r.owner);
        }
        if let Some(kind) = shared.filter(|_| r.owner != 0) {
            self.selections.requests.retain(|r| !matches!(r.purpose, Purpose::Offer(k) if k == kind));
            self.ask_owner(kind, "TARGETS", Purpose::Offer(kind));
        }
        Ok(())
    }

    pub fn convert_selection(&mut self, c: u32, r: ConvertSelectionRequest) -> Res {
        self.window(r.requestor)?;
        self.check_atom(r.selection)?;
        self.check_atom(r.target)?;
        if self.is_shared(r.selection).is_none() || self.may_paste(c, r.selection) {
            self.convert(c, r);
        } else if self.selections.unseen.iter().filter(|u| u.0 == c).count() < MAX_TRANSFERS {
            self.selections.unseen.push((c, r));
        } else {
            self.answer(c, &r, None);
        }
        Ok(())
    }

    pub fn has_unseen(&self) -> bool {
        !self.selections.unseen.is_empty()
    }

    /// Answer apps that aren't in use. The user is never asked about it: many look at everything that is copied without
    /// need, such as Wine. So only those can see it that the user has allowed that in Settings.
    pub fn paste_unseen(&mut self, bus: &mut Bus) {
        for (c, r) in std::mem::take(&mut self.selections.unseen) {
            let process = self.clients.get(&c).map_or(0, |c| c.process);
            match self.used.permits.is_decided(bus, c, process, "clipboard") {
                Ok(Some(true)) => self.convert(c, r),
                Ok(_) => self.answer(c, &r, None),
                Err(e) => {
                    self.sent::<()>(Err(e));
                    return;
                }
            }
        }
    }

    fn convert(&mut self, c: u32, r: ConvertSelectionRequest) {
        match self.selections.owners.get(&r.selection) {
            Some(s) if s.client != 0 => {
                let e = SelectionRequestEvent {
                    response_type: SELECTION_REQUEST_EVENT,
                    sequence: 0,
                    time: r.time,
                    owner: s.window,
                    requestor: r.requestor,
                    selection: r.selection,
                    target: r.target,
                    property: r.property,
                };
                self.event(s.client, e);
            }
            Some(s) if s.window == BRIDGE => self.fetch(c, r),
            _ => self.answer(c, &r, None),
        }
    }

    /// Say that the data is there, or that there won't be any.
    fn answer(&mut self, c: u32, r: &ConvertSelectionRequest, data: Option<(u32, u8, Vec<u8>)>) {
        // Old apps leave the choice of the property to the owner.
        let property = if r.property == 0 { r.target } else { r.property };
        let there = data.is_some() && self.windows.contains_key(&r.requestor);
        if let Some((kind, format, data)) = data {
            self.set_property(r.requestor, property, kind, format, data);
        }
        let e = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: r.time,
            requestor: r.requestor,
            selection: r.selection,
            target: r.target,
            property: if there { property } else { 0 },
        };
        self.event(c, e);
    }

    // From other layers to apps here.

    /// Somebody else offers something, or nobody does. Ours come back too.
    pub fn offered(&mut self, kind: Kind, offer: u32, source: u32) {
        let formats = if source == 0 { self.display.formats(kind, offer) } else { None };
        let there = formats.is_some();
        self.selections.offered[kind as usize] = formats.map(|f| (offer, f));
        if kind == Kind::Dragged {
            self.drag_offered(offer, source);
        }
        let selection = self.selection_of(kind);
        let old = self.selections.owners.get(&selection).map(|o| o.client);
        if there {
            let since = self.time();
            self.clear_owner(selection, since);
            self.selections.owners.insert(selection, Selection { client: 0, window: BRIDGE, since });
            self.announce_selection(selection, 0);
        } else if old == Some(0) {
            self.selections.owners.remove(&selection);
            self.announce_selection(selection, 0);
        }
    }

    /// The same for what is being dragged.
    pub fn drag_types(&mut self) -> Vec<u32> {
        let formats = self.selections.offered[Kind::Dragged as usize].as_ref().map(|o| o.1.clone());
        self.targets(&formats.unwrap_or_default())
    }

    /// What another layer's formats are called here.
    pub fn targets(&mut self, formats: &[String]) -> Vec<u32> {
        let mut all: Vec<u32> = formats.iter().map(|f| self.atom(f)).collect();
        if formats.iter().any(|f| f == UTF8 || f == PLAIN) {
            all.extend(["UTF8_STRING", "STRING", "TEXT"].map(|t| self.atom(t)));
        }
        all.sort();
        all.dedup();
        all
    }

    fn fetch(&mut self, c: u32, r: ConvertSelectionRequest) {
        let found = Kind::ALL.into_iter().find(|k| self.selection_of(*k) == r.selection);
        // What is dragged is only for the app that it is over.
        let found = found.filter(|k| *k != Kind::Dragged || self.is_dragged_over(c));
        let offered = found.and_then(|k| self.selections.offered[k as usize].clone());
        let Some((offer, formats)) = offered else { return self.answer(c, &r, None) };
        let name = String::from_utf8_lossy(self.atom_name(r.target)).into_owned();
        let atom = self.atom("ATOM");
        match &name[..] {
            "TARGETS" => {
                let mut all = ["TARGETS", "TIMESTAMP"].map(|t| self.atom(t)).to_vec();
                all.extend(self.targets(&formats));
                let data = all.iter().flat_map(|a| a.to_le_bytes()).collect();
                return self.answer(c, &r, Some((atom, 32, data)));
            }
            "TIMESTAMP" => {
                let since = self.selections.owners.get(&r.selection).map_or(0, |s| s.since);
                let integer = self.atom("INTEGER");
                return self.answer(c, &r, Some((integer, 32, since.to_le_bytes().into())));
            }
            _ => {}
        }
        let has = |n: &str| formats.iter().any(|f| f == n);
        let is_text = matches!(&name[..], "UTF8_STRING" | "STRING" | "TEXT");
        let wanted = match () {
            // Wayland apps offer the old names too, but mean UTF-8 by them all.
            _ if is_text && has(UTF8) => UTF8,
            _ if has(&name) => &name[..],
            _ if is_text && has(PLAIN) => PLAIN,
            _ => return self.answer(c, &r, None),
        };
        if self.selections.arrivals.iter().filter(|a| a.client == c).count() >= MAX_TRANSFERS {
            return self.answer(c, &r, None);
        }
        let kind = if name == "TEXT" { self.atom("UTF8_STRING") } else { r.target };
        // Cut off no more than what fits in memory with a few others.
        let Ok((data, to)) = Incoming::new(MAX_DATA) else { return self.answer(c, &r, None) };
        let latin = name == "STRING" && wanted != name;
        let sent = self.display.paste(offer, wanted, &to);
        self.sent(sent);
        self.selections.arrivals.push(Arrival { client: c, question: r, data, kind, latin });
    }

    /// Move data along in both directions.
    pub fn move_data(&mut self) {
        self.selections.outgoing.go_on();
        let mut i = 0;
        while i < self.selections.arrivals.len() {
            if !self.selections.arrivals[i].data.go_on() {
                i += 1;
                continue;
            }
            let mut a = self.selections.arrivals.remove(i);
            let data = a.data.take();
            let data = if a.latin { to_latin(&data) } else { data };
            self.answer(a.client, &a.question, Some((a.kind, 8, data)));
        }
    }

    // From apps here to other layers.

    /// Ask the owner of a selection for something.
    fn ask_owner(&mut self, kind: Kind, target: &str, purpose: Purpose) {
        let target = self.atom(target);
        self.ask_for(kind, target, purpose);
    }

    fn ask_for(&mut self, kind: Kind, target: u32, purpose: Purpose) {
        let selection = self.selection_of(kind);
        let Some((client, owner, time)) =
            self.selections.owners.get(&selection).map(|o| (o.client, o.window, o.since)).filter(|o| o.0 != 0)
        else {
            return;
        };
        self.selections.requests.retain(|r| r.since.elapsed() < PATIENCE);
        if self.selections.requests.len() >= MAX_TRANSFERS {
            self.selections.requests.remove(0);
        }
        // Names that are used again, since there is no way to forget one.
        self.selections.last_property = (self.selections.last_property + 1) % (2 * MAX_TRANSFERS as u32);
        let property = self.atom(&format!("_BLACKWIND_{}", self.selections.last_property));
        let (data, since) = (vec![], Instant::now());
        self.selections.requests.push(Request {
            client,
            selection,
            target,
            property,
            purpose,
            data,
            parts: false,
            since,
            tries: 1,
        });
        self.question(client, owner, time, (selection, target, property));
    }

    fn question(&mut self, client: u32, owner: u32, time: u32, (selection, target, property): (u32, u32, u32)) {
        let e = SelectionRequestEvent {
            response_type: SELECTION_REQUEST_EVENT,
            sequence: 0,
            time,
            owner,
            requestor: BRIDGE,
            selection,
            target,
            property,
        };
        self.event(client, e);
    }

    /// When to ask again.
    pub fn ask_again_at(&self) -> Option<Instant> {
        self.selections.requests.iter().filter_map(Request::again_at).min()
    }

    /// We ask at once after an app has said that it copied something. Wine can
    /// read that together with an answer that it was waiting for, and then doesn't
    /// look at it until something else comes.
    pub fn ask_again(&mut self) {
        let now = Instant::now();
        let mut due = vec![];
        for q in self.selections.requests.iter_mut().filter(|q| q.again_at().is_some_and(|at| at <= now)) {
            q.tries += 1;
            due.push((q.client, (q.selection, q.target, q.property)));
        }
        for (client, what) in due {
            if let Some(o) = self.selections.owners.get(&what.0).filter(|o| o.client == client) {
                self.question(client, o.window, o.since, what);
            }
        }
    }

    /// An app writes a property of our window: what we have asked for.
    pub fn bridge_property(&mut self, c: u32, r: ChangePropertyRequest) {
        let incr = self.atom("INCR");
        let list = &mut self.selections.requests;
        let Some(i) = list.iter().position(|q| (q.client, q.property) == (c, r.property)) else { return };
        let q = &mut list[i];
        q.since = Instant::now();
        if r.type_ == incr {
            q.parts = true;
            return;
        }
        if q.data.len() + r.data.len() > MAX_DATA {
            list.remove(i);
        } else if q.parts && r.data.is_empty() {
            let q = list.remove(i);
            self.arrived(q);
        } else {
            q.data.extend_from_slice(&r.data);
            if q.parts {
                self.property_taken(r.property);
            }
        }
    }

    /// Deleting the property means that the next part may come.
    fn property_taken(&mut self, atom: u32) {
        let e = PropertyNotifyEvent {
            response_type: PROPERTY_NOTIFY_EVENT,
            sequence: 0,
            window: BRIDGE,
            atom,
            time: self.time(),
            state: Property::DELETE,
        };
        self.tell(BRIDGE, EventMask::PROPERTY_CHANGE, e);
    }

    /// An app says that it has answered us.
    pub fn bridge_event(&mut self, c: u32, e: &[u8; 32]) {
        let number = |i: usize| u32::from_le_bytes(e[i..i + 4].try_into().unwrap());
        let (selection, target, property) = (number(12), number(16), number(20));
        if e[0] & 0x7f != SELECTION_NOTIFY_EVENT {
            return self.drag_message(c, e);
        }
        let list = &mut self.selections.requests;
        let is = |q: &Request| {
            (q.client, q.selection, q.target) == (c, selection, target) && (property == 0 || q.property == property)
        };
        let Some(i) = list.iter().position(is) else { return };
        if property == 0 {
            let mut q = list.remove(i);
            q.data.clear();
            self.arrived(q);
        } else if list[i].parts {
            self.property_taken(property);
        } else {
            let q = list.remove(i);
            self.arrived(q);
        }
    }

    fn arrived(&mut self, q: Request) {
        match q.purpose {
            Purpose::Offer(kind) => {
                let atoms: Vec<u32> = q.data.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
                self.give(kind, &atoms);
            }
            Purpose::Give { to, latin } => {
                let data = if latin { from_latin(&q.data) } else { q.data };
                self.selections.outgoing.send(to, Rc::new(data));
            }
        }
    }

    /// Offer what an app has, in all formats that others may know.
    pub fn give(&mut self, kind: Kind, targets: &[u32]) {
        let mut formats: Vec<Format> = vec![];
        for t in targets.iter().take(1000).filter(|t| self.check_atom(**t).is_ok()) {
            if let Ok(name) = std::str::from_utf8(self.atom_name(*t)) {
                if name.contains('/') || name == SECRET {
                    formats.push(Format { name: name.into(), target: *t, latin: false });
                }
            }
        }
        let (utf8, latin) = (self.atom("UTF8_STRING"), self.atom("STRING"));
        // Really old ones don't even answer, but then they have only this.
        let has_text = targets.contains(&utf8) || targets.contains(&latin) || targets.is_empty();
        for name in [UTF8, PLAIN].into_iter().filter(|_| has_text) {
            if !formats.iter().any(|f| f.name == name) {
                let good = targets.contains(&utf8);
                formats.push(Format { name: name.into(), target: if good { utf8 } else { latin }, latin: !good });
            }
        }
        self.selections.last_source = self.selections.last_source.wrapping_add(1).max(1);
        let source = self.selections.last_source;
        let names: Vec<String> = formats.iter().map(|f| f.name.clone()).collect();
        self.selections.given[kind as usize] = Some(Given { source, formats });
        let r = self.display.offer(kind, source, &names);
        self.sent(r);
    }

    /// Stop offering what an app had in a selection.
    fn take_back(&mut self, selection: u32) {
        for kind in Kind::ALL {
            if self.selection_of(kind) == selection {
                if let Some(g) = self.selections.given[kind as usize].take() {
                    let r = self.display.offer(kind, g.source, &[]);
                    self.sent(r);
                }
            }
        }
    }

    /// Whether something that an app here gives to others has this number.
    pub fn is_given(&self, kind: Kind, source: u32) -> bool {
        self.selections.given[kind as usize].as_ref().is_some_and(|g| g.source == source)
    }

    /// Somebody else has copied something, so the app here isn't the owner of
    /// the selection any more.
    pub fn cancelled(&mut self, kind: Kind, source: u32) {
        if !self.is_given(kind, source) {
            return;
        }
        self.selections.given[kind as usize] = None;
        if kind == Kind::Dragged {
            self.drag_cancelled();
        } else {
            let (selection, time) = (self.selection_of(kind), self.time());
            self.clear_owner(selection, time);
            self.selections.owners.remove(&selection);
            self.announce_selection(selection, 0);
        }
    }

    /// Somebody wants what an app here has offered.
    pub fn paste(&mut self, p: Paste) {
        // Without an answer the pipe closes, which says it all.
        let given = self.selections.given[p.kind as usize].as_ref().filter(|g| g.source == p.source);
        let format = given.and_then(|g| g.formats.iter().find(|f| f.name == p.format));
        if let Some((target, latin)) = format.map(|f| (f.target, f.latin)) {
            self.ask_for(p.kind, target, Purpose::Give { to: p.to, latin });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_text() {
        assert_eq!(to_latin("é€x".as_bytes()), [0xe9, b'?', b'x']);
        assert_eq!(from_latin(&[0xe9, b'x']), "éx".as_bytes());
    }
}
