// SPDX-License-Identifier: MIT
//! Who is on the bus, what they are called, and who gets which message.
//!
//! Nothing here does input or output, so that it can be tested on its own.
use crate::wire::{is_bus_name, Handles, Message, Writer, CALL, ERROR, NO_AUTO_START, NO_REPLY, REPLY, SIGNAL};
use std::collections::{BTreeMap, BTreeSet};

pub const DRIVER: &str = "org.freedesktop.DBus";
const DRIVER_PATH: &str = "/org/freedesktop/DBus";
/// The number of the services we provide ourselves.
const US: u32 = 0;
/// For each app: matches, names, and calls that wait for an answer.
const MAX_EACH: usize = 4096;

pub const FAILED: &str = "org.freedesktop.DBus.Error.Failed";
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const NO_OWNER: &str = "org.freedesktop.DBus.Error.NameHasNoOwner";
pub const NO_SERVICE: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
const NOT_SUPPORTED: &str = "org.freedesktop.DBus.Error.NotSupported";
const LIMITS: &str = "org.freedesktop.DBus.Error.LimitsExceeded";

const INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.DBus">
<method name="Hello"><arg direction="out" type="s"/></method>
<method name="RequestName"><arg direction="in" type="s"/><arg direction="in" type="u"/><arg direction="out" type="u"/></method>
<method name="ReleaseName"><arg direction="in" type="s"/><arg direction="out" type="u"/></method>
<method name="ListNames"><arg direction="out" type="as"/></method>
<method name="ListActivatableNames"><arg direction="out" type="as"/></method>
<method name="StartServiceByName"><arg direction="in" type="s"/><arg direction="in" type="u"/><arg direction="out" type="u"/></method>
<method name="NameHasOwner"><arg direction="in" type="s"/><arg direction="out" type="b"/></method>
<method name="GetNameOwner"><arg direction="in" type="s"/><arg direction="out" type="s"/></method>
<method name="AddMatch"><arg direction="in" type="s"/></method>
<method name="RemoveMatch"><arg direction="in" type="s"/></method>
<method name="GetId"><arg direction="out" type="s"/></method>
<signal name="NameOwnerChanged"><arg type="s"/><arg type="s"/><arg type="s"/></signal>
<signal name="NameAcquired"><arg type="s"/></signal>
<signal name="NameLost"><arg type="s"/></signal>
</interface><interface name="org.freedesktop.DBus.Monitoring">
<method name="BecomeMonitor"><arg direction="in" type="as"/><arg direction="in" type="u"/></method>
</interface></node>"#;

/// Which signals an app wants.
#[derive(Default)]
struct Rule {
    kind: Option<u8>,
    sender: Option<String>,
    interface: Option<String>,
    member: Option<String>,
    path: Option<String>,
    below: Option<String>,
    destination: Option<String>,
    arguments: Vec<(usize, String)>,
}

impl Rule {
    /// `key='value',key='value'`. None if it isn't one.
    fn parse(text: &str) -> Option<Rule> {
        let mut rule = Rule::default();
        let mut chars = text.chars().peekable();
        while chars.peek().is_some() {
            let key: String = std::iter::from_fn(|| chars.next_if(|c| *c != '=')).collect();
            chars.next()?;
            let (mut value, mut quoted) = (String::new(), false);
            loop {
                match chars.next() {
                    Some('\'') => quoted = !quoted,
                    Some('\\') if !quoted && chars.peek() == Some(&'\'') => value.extend(chars.next()),
                    None | Some(',') if !quoted => break,
                    Some(c) => value.push(c),
                    None => return None,
                }
            }
            match key.trim() {
                "type" => {
                    let kinds = ["method_call", "method_return", "error", "signal"];
                    rule.kind = Some(kinds.iter().position(|k| *k == value)? as u8 + 1);
                }
                "sender" => rule.sender = Some(value),
                "interface" => rule.interface = Some(value),
                "member" => rule.member = Some(value),
                "path" => rule.path = Some(value),
                "path_namespace" => rule.below = Some(value),
                "destination" => rule.destination = Some(value),
                // BecomeMonitor rules are always treated as eavesdropping rules.
                "eavesdrop" if value == "true" || value == "false" => {}
                "eavesdrop" => return None,
                key => match key.strip_prefix("arg").map(str::parse) {
                    Some(Ok(n)) if n < 64 => rule.arguments.push((n, value)),
                    // Less common ones. Apps check what they get in any case,
                    // so sending them too much does no harm.
                    _ => {}
                },
            }
        }
        Some(rule)
    }

    /// `sender` has every name of who sent the message.
    fn fits(&self, m: &Message, sender: &dyn Fn(&str) -> bool, texts: &[Option<&str>]) -> bool {
        let same = |wanted: &Option<String>, is: &str| wanted.as_deref().is_none_or(|w| w == is);
        let below = |b: &str| b == "/" || m.path.strip_prefix(b).is_some_and(|r| r.is_empty() || r.starts_with('/'));
        self.kind.is_none_or(|k| k == m.kind)
            && same(&self.interface, &m.interface)
            && same(&self.member, &m.member)
            && same(&self.path, &m.path)
            && same(&self.destination, &m.destination)
            && self.below.as_deref().is_none_or(below)
            && self.sender.as_deref().is_none_or(sender)
            && self.arguments.iter().all(|(n, wanted)| texts.get(*n).copied().flatten() == Some(wanted))
    }
}

struct Peer {
    said_hello: bool,
    user: u32,
    process: u32,
    /// Whether it can get handles.
    handles: bool,
    /// A monitor receives matching messages but cannot send any.
    monitor: bool,
    rules: Vec<(String, Rule)>,
}

struct Owner {
    peer: u32,
    replaceable: bool,
}

bw_abi::keep!(struct Rule { kind, sender, interface, member, path, below, destination = None, arguments });
bw_abi::keep!(struct Peer { said_hello, user, process, handles, monitor = false, rules });
bw_abi::keep!(struct Owner { peer, replaceable });
bw_abi::keep!(struct Broker {
    id, serial, peers, names, waiting, out, calls, wanted = vec![], answers, heard
} new { listen: &crate::tray::LISTEN });

pub struct Broker {
    id: String,
    serial: u32,
    peers: BTreeMap<u32, Peer>,
    /// Who has a name, followed by those waiting for it.
    names: BTreeMap<String, Vec<Owner>>,
    /// Who has to answer, whom, and which call.
    waiting: BTreeSet<(u32, u32, u32)>,
    /// Messages to deliver.
    pub out: Vec<(u32, Vec<u8>, Handles)>,
    /// Calls to the services we provide, with who made them.
    pub calls: Vec<(u32, Message)>,
    /// Calls to names that nobody has, and questions about those. See `services`.
    pub wanted: Vec<(u32, Message)>,
    /// What came back for our own calls, by their numbers.
    pub answers: Vec<(u32, Message)>,
    /// Signals with an interface from `listen`, and who sent them.
    pub heard: Vec<(u32, Message)>,
    listen: &'static [&'static str],
}

fn unique(peer: u32) -> String {
    format!(":1.{peer}")
}

impl Broker {
    /// `services` are names that belong to us. We also get signals of these
    /// interfaces.
    pub fn new(id: &str, services: &[&str], listen: &'static [&'static str]) -> Broker {
        let mut new = Broker {
            id: id.into(),
            serial: 0,
            peers: BTreeMap::new(),
            names: BTreeMap::new(),
            waiting: BTreeSet::new(),
            out: vec![],
            calls: vec![],
            wanted: vec![],
            answers: vec![],
            heard: vec![],
            listen,
        };
        new.provide(services);
        new
    }

    /// These names are ours. The version before this one may not have had them all.
    pub fn provide(&mut self, services: &[&str]) {
        for s in services {
            let owners = self.names.entry(s.to_string()).or_default();
            if owners.first().is_none_or(|o| o.peer != US) {
                owners.insert(0, Owner { peer: US, replaceable: false });
            }
        }
    }

    pub fn join(&mut self, peer: u32, user: u32, process: u32) {
        self.peers
            .insert(peer, Peer { said_hello: false, user, process, handles: false, monitor: false, rules: vec![] });
    }

    /// The app has said that it can get handles.
    pub fn takes_handles(&mut self, peer: u32) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.handles = true;
        }
    }

    pub fn leave(&mut self, peer: u32) {
        let Some(old) = self.peers.remove(&peer) else { return };
        let names: Vec<String> = self.names.keys().cloned().collect();
        for n in &names {
            self.give_up(peer, n);
        }
        if old.said_hello {
            self.owner_changed(&unique(peer), Some(peer), None);
        }
        // Nobody will answer these any more.
        for w @ (callee, caller, serial) in self.waiting.clone() {
            if callee == peer || caller == peer {
                self.waiting.remove(&w);
            }
            if callee == peer && caller != peer {
                let call = Message { serial, ..Default::default() };
                self.refuse(caller, &call, "org.freedesktop.DBus.Error.NoReply", "The app has left the bus");
            }
        }
    }

    /// Who has this name, or is called that.
    pub fn find(&self, name: &str) -> Option<u32> {
        if let Some(n) = name.strip_prefix(":1.") {
            let peer = n.parse().ok().filter(|p| unique(*p) == name)?;
            return (peer == US || self.peers.get(&peer)?.said_hello).then_some(peer);
        }
        self.names.get(name)?.first().map(|o| o.peer)
    }

    // Sending.

    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        self.serial
    }

    /// False if the app can't get this message. It would close the connection.
    fn send(&mut self, to: u32, m: &Message) -> bool {
        if to == US && m.expects == 0 {
            self.answers.push((m.reply_to, m.clone()));
            return true;
        }
        let fits = m.expects == 0 || self.peers.get(&to).is_some_and(|p| p.handles);
        if fits {
            self.out.push((to, m.encode(), m.handles.clone()));
        }
        fits
    }

    fn respond(&mut self, to: u32, call: &Message, m: Message) {
        if call.flags & NO_REPLY == 0 {
            // From the name that was called, or the one behind it.
            let sender = if [DRIVER, ""].contains(&&*call.destination) { DRIVER.into() } else { unique(US) };
            let serial = self.next_serial();
            let m = Message { serial, sender, reply_to: call.serial, destination: unique(to), flags: NO_REPLY, ..m };
            self.observe(US, &m);
            self.send(to, &m);
        }
    }

    /// Call an app. The answer comes to `answers` with the number that this
    /// returns, sooner or later: apps can take as long as they want.
    pub fn call(&mut self, to: u32, path: &str, method: (&str, &str), signature: &str, body: Vec<u8>) -> u32 {
        let serial = self.tell(to, path, method, signature, body, 0);
        self.waiting.insert((to, US, serial));
        serial
    }

    /// Call an app that doesn't have to answer.
    pub fn post(&mut self, to: u32, path: &str, method: (&str, &str), signature: &str, body: Vec<u8>) {
        self.tell(to, path, method, signature, body, NO_REPLY);
    }

    fn tell(&mut self, to: u32, path: &str, method: (&str, &str), signature: &str, body: Vec<u8>, flags: u8) -> u32 {
        let serial = self.next_serial();
        let m = Message {
            kind: CALL,
            flags,
            serial,
            path: path.into(),
            interface: method.0.into(),
            member: method.1.into(),
            sender: unique(US),
            destination: unique(to),
            signature: signature.into(),
            body,
            ..Default::default()
        };
        self.send(to, &m);
        serial
    }

    pub fn answer(&mut self, to: u32, call: &Message, signature: &str, body: Vec<u8>) {
        self.respond(to, call, Message { kind: REPLY, signature: signature.into(), body, ..Default::default() });
    }

    pub fn refuse(&mut self, to: u32, call: &Message, error: &str, text: &str) {
        let body = Writer::default().string(text).done();
        self.respond(
            to,
            call,
            Message { kind: ERROR, error: error.into(), signature: "s".into(), body, ..Default::default() },
        );
    }

    pub fn fail(&mut self, to: u32, call: &Message, text: &str) {
        self.refuse(to, call, FAILED, text);
    }

    pub fn unknown_method(&mut self, to: u32, call: &Message) {
        let text = format!("There is no method {} in {} at {}", call.member, call.interface, call.path);
        self.refuse(to, call, UNKNOWN_METHOD, &text);
    }

    /// The process of an app.
    pub fn process(&self, peer: u32) -> u32 {
        self.peers.get(&peer).map_or(0, |p| p.process)
    }

    pub fn is_here(&self, peer: u32) -> bool {
        self.peers.contains_key(&peer)
    }

    /// A signal that is only for this app.
    pub fn emit_to(&mut self, to: u32, path: &str, signal: (&str, &str), signature: &str, body: Vec<u8>) {
        let m = self.signal(path, signal.0, signal.1, signature, body);
        let m = Message { sender: unique(US), destination: unique(to), ..m };
        self.observe(US, &m);
        self.send(to, &m);
    }

    /// A signal from one of our services.
    pub fn emit(&mut self, path: &str, interface: &str, member: &str, signature: &str, body: Vec<u8>) {
        let m = self.signal(path, interface, member, signature, body);
        self.broadcast(US, &Message { sender: unique(US), ..m });
    }

    fn signal(&mut self, path: &str, interface: &str, member: &str, signature: &str, body: Vec<u8>) -> Message {
        Message {
            kind: SIGNAL,
            flags: NO_REPLY,
            serial: self.next_serial(),
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            sender: DRIVER.into(),
            signature: signature.into(),
            body,
            ..Default::default()
        }
    }

    fn broadcast(&mut self, from: u32, m: &Message) {
        self.observe(from, m);
        let texts = m.texts();
        let sender = |name: &str| name == m.sender || m.sender != DRIVER && self.find(name) == Some(from);
        let mut bytes = None;
        let mut out = vec![];
        for (id, p) in &self.peers {
            if !p.monitor && (m.expects == 0 || p.handles) && p.rules.iter().any(|(_, r)| r.fits(m, &sender, &texts)) {
                out.push((*id, bytes.get_or_insert_with(|| m.encode()).clone(), m.handles.clone()));
            }
        }
        self.out.extend(out);
    }

    fn owner_changed(&mut self, name: &str, old: Option<u32>, new: Option<u32>) {
        let text = |p: Option<u32>| p.map(unique).unwrap_or_default();
        let body = Writer::default().string(name).string(&text(old)).string(&text(new)).done();
        let m = self.signal(DRIVER_PATH, DRIVER, "NameOwnerChanged", "sss", body);
        self.broadcast(US, &m);
        for (peer, member) in [(old, "NameLost"), (new, "NameAcquired")] {
            if let Some(p) = peer.filter(|p| self.peers.contains_key(p)) {
                let m = self.signal(DRIVER_PATH, DRIVER, member, "s", Writer::default().string(name).done());
                let m = Message { destination: unique(p), ..m };
                self.observe(US, &m);
                self.send(p, &m);
            }
        }
    }

    // Names.

    /// The answer is a number from the specification.
    fn request_name(&mut self, peer: u32, name: &str, flags: u32) -> u32 {
        let (replaceable, replace, dont_wait) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
        let list = self.names.entry(name.into()).or_default();
        let old = list.first().map(|o| o.peer);
        if old == Some(peer) {
            list[0].replaceable = replaceable;
            return 4;
        }
        list.retain(|o| o.peer != peer);
        match list.first() {
            Some(first) if !(replace && first.replaceable) => {
                if dont_wait {
                    return 3;
                }
                list.push(Owner { peer, replaceable });
                2
            }
            _ => {
                list.insert(0, Owner { peer, replaceable });
                self.owner_changed(name, old, Some(peer));
                1
            }
        }
    }

    /// Like above.
    fn give_up(&mut self, peer: u32, name: &str) -> u32 {
        let Some(list) = self.names.get_mut(name) else { return 2 };
        let Some(at) = list.iter().position(|o| o.peer == peer) else { return 3 };
        list.remove(at);
        let new = list.first().map(|o| o.peer);
        if list.is_empty() {
            self.names.remove(name);
        }
        if at == 0 {
            self.owner_changed(name, Some(peer), new);
        }
        1
    }

    // Receiving.

    /// Handle a message from an app. False if the app has to go.
    pub fn receive(&mut self, from: u32, mut m: Message) -> bool {
        if self.peers.get(&from).is_some_and(|p| p.monitor) {
            // Monitor connections are receive-only by definition.
            return false;
        }
        let to_driver = m.kind == CALL && (m.destination == DRIVER || m.destination.is_empty());
        if !self.peers[&from].said_hello && !(to_driver && m.member == "Hello") {
            return false;
        }
        m.sender = unique(from);
        if m.kind != SIGNAL || !m.destination.is_empty() {
            self.observe(from, &m);
        }
        match m.kind {
            CALL if to_driver => self.driver(from, &m),
            CALL => self.pass_on(from, m),
            REPLY | ERROR => {
                // Only to those who asked.
                if let Some(to) = self.find(&m.destination) {
                    if self.waiting.remove(&(from, to, m.reply_to)) && !self.send(to, &m) {
                        let call = Message { serial: m.reply_to, ..Default::default() };
                        self.refuse(to, &call, NOT_SUPPORTED, "The answer has file descriptors");
                    }
                }
            }
            SIGNAL if m.destination.is_empty() => {
                self.broadcast(from, &m);
                if self.listen.contains(&&*m.interface) {
                    self.heard.push((from, m));
                }
            }
            SIGNAL => {
                if let Some(to) = self.find(&m.destination).filter(|t| *t != US) {
                    self.send(to, &m);
                }
            }
            // The specification says to ignore kinds we don't know.
            _ => {}
        }
        true
    }

    fn pass_on(&mut self, from: u32, m: Message) {
        match self.find(&m.destination) {
            Some(US) => self.calls.push((from, m)),
            Some(to) => {
                if m.flags & NO_REPLY == 0 {
                    let mine = self.waiting.iter().filter(|w| w.1 == from).count();
                    if mine >= MAX_EACH {
                        return self.refuse(from, &m, LIMITS, "Too many calls are waiting for an answer");
                    }
                    self.waiting.insert((to, from, m.serial));
                }
                if !self.send(to, &m) {
                    self.waiting.remove(&(to, from, m.serial));
                    self.refuse(from, &m, NOT_SUPPORTED, "The app can't get file descriptors");
                }
            }
            None if m.destination.starts_with(':') => {
                self.refuse(from, &m, NO_OWNER, &format!("The name {} is not on the bus", m.destination));
            }
            None if m.flags & NO_AUTO_START != 0 => {
                self.refuse(from, &m, NO_SERVICE, &format!("The name {} is not on the bus", m.destination));
            }
            None => self.wanted.push((from, m)),
        }
    }

    pub fn is_for_driver(&self, m: &Message) -> bool {
        m.destination == DRIVER || m.destination.is_empty()
    }

    /// Which service something in `wanted` is about.
    pub fn wanted_name(&self, m: &Message) -> String {
        if self.is_for_driver(m) {
            return m.texts().first().copied().flatten().unwrap_or_default().into();
        }
        m.destination.clone()
    }

    /// The service for something from `wanted` is there.
    pub fn deliver_late(&mut self, from: u32, m: Message) {
        if !self.is_here(from) {
            return;
        }
        match self.is_for_driver(&m) {
            true => self.answer(from, &m, "u", crate::services::has_started()),
            false => self.pass_on(from, m),
        }
    }

    /// Answer which services could start.
    pub fn list<'a>(&mut self, to: u32, call: &Message, names: impl Iterator<Item = &'a String>) {
        let names: Vec<&str> = std::iter::once(DRIVER).chain(names.map(|n| &**n)).collect();
        self.answer(to, call, "as", Writer::default().strings(names.into_iter()).done());
    }

    fn driver(&mut self, from: u32, m: &Message) {
        let texts = m.texts();
        let name = texts.first().copied().flatten().unwrap_or_default().to_string();
        let w = Writer::default;
        let wanted = match &*m.member {
            "RequestName" | "StartServiceByName" => "su",
            "ReleaseName"
            | "NameHasOwner"
            | "GetNameOwner"
            | "ListQueuedOwners"
            | "AddMatch"
            | "RemoveMatch"
            | "GetConnectionUnixUser"
            | "GetConnectionUnixProcessID"
            | "GetConnectionCredentials" => "s",
            "BecomeMonitor" => "asu",
            _ => &m.signature,
        };
        if m.signature != wanted {
            return self.refuse(from, m, INVALID, &format!("{} takes {wanted}, not {}", m.member, m.signature));
        }
        let interface = m.interface.strip_prefix("org.freedesktop.DBus.").unwrap_or_default();
        match (interface, &*m.member) {
            ("Peer", "Ping") => self.answer(from, m, "", vec![]),
            ("Peer", "GetMachineId") => self.answer(from, m, "s", w().string(&self.id).done()),
            ("Introspectable", "Introspect") => self.answer(from, m, "s", w().string(INTROSPECTION).done()),
            ("Monitoring", "BecomeMonitor") => self.become_monitor(from, m),
            // We have none.
            ("Properties", "GetAll") => self.answer(from, m, "a{sv}", w().numbers(&[]).done()),
            ("", member) => self.driver_method(from, m, member, &name),
            _ => self.unknown_method(from, m),
        }
    }

    fn driver_method(&mut self, from: u32, m: &Message, member: &str, name: &str) {
        let w = Writer::default;
        match member {
            "Hello" => {
                let peer = self.peers.get_mut(&from).unwrap();
                if std::mem::replace(&mut peer.said_hello, true) {
                    return self.fail(from, m, "Hello was sent already");
                }
                self.answer(from, m, "s", w().string(&unique(from)).done());
                self.owner_changed(&unique(from), None, Some(from));
            }
            "RequestName" => {
                let mut r = m.arguments();
                let flags = r.string().and_then(|_| r.u32()).unwrap_or(0);
                if !is_bus_name(name) || name == DRIVER {
                    return self.refuse(from, m, INVALID, &format!("{name} can't be a name"));
                }
                if self.names.values().flatten().filter(|o| o.peer == from).count() >= MAX_EACH {
                    return self.refuse(from, m, LIMITS, "Too many names");
                }
                let result = self.request_name(from, name, flags);
                self.answer(from, m, "u", w().u32(result).done());
            }
            "ReleaseName" => {
                let result = self.give_up(from, name);
                self.answer(from, m, "u", w().u32(result).done());
            }
            "ListNames" => {
                let peers = self.peers.iter().filter(|(_, p)| p.said_hello).map(|(id, _)| unique(*id));
                let list: Vec<String> =
                    [DRIVER.into(), unique(US)].into_iter().chain(self.names.keys().cloned()).chain(peers).collect();
                self.answer(from, m, "as", w().strings(list.iter().map(|s| &**s)).done());
            }
            "ListActivatableNames" => self.wanted.push((from, m.clone())),
            "NameHasOwner" => {
                let found = name == DRIVER || self.find(name).is_some();
                self.answer(from, m, "b", w().u32(found as u32).done());
            }
            "StartServiceByName" if name == DRIVER || self.find(name).is_some() => {
                self.answer(from, m, "u", w().u32(2).done());
            }
            "StartServiceByName" => self.wanted.push((from, m.clone())),
            "AddMatch" => {
                let peer = self.peers.get_mut(&from).unwrap();
                match Rule::parse(name) {
                    _ if peer.rules.len() >= MAX_EACH => self.refuse(from, m, LIMITS, "Too many matches"),
                    Some(rule) => {
                        peer.rules.push((name.into(), rule));
                        self.answer(from, m, "", vec![]);
                    }
                    None => self.refuse(from, m, "org.freedesktop.DBus.Error.MatchRuleInvalid", name),
                }
            }
            "RemoveMatch" => {
                let rules = &mut self.peers.get_mut(&from).unwrap().rules;
                match rules.iter().position(|r| r.0 == name) {
                    Some(i) => {
                        rules.remove(i);
                        self.answer(from, m, "", vec![]);
                    }
                    None => self.refuse(from, m, "org.freedesktop.DBus.Error.MatchRuleNotFound", name),
                }
            }
            "GetId" => self.answer(from, m, "s", w().string(&self.id).done()),
            // systemb gives programs their environment, not the apps.
            "UpdateActivationEnvironment" | "ReloadConfig" => self.answer(from, m, "", vec![]),
            "GetNameOwner"
            | "ListQueuedOwners"
            | "GetConnectionUnixUser"
            | "GetConnectionUnixProcessID"
            | "GetConnectionCredentials" => {
                let found = if name == DRIVER { Some(US) } else { self.find(name) };
                let Some(id) = found else {
                    return self.refuse(from, m, NO_OWNER, &format!("The name {name} is not on the bus"));
                };
                let ours = (self.peers[&from].user, std::process::id());
                let peer = self.peers.get(&id).map_or(ours, |p| (p.user, p.process));
                let owner = if name == DRIVER { DRIVER.to_string() } else { unique(id) };
                match member {
                    "GetNameOwner" => self.answer(from, m, "s", w().string(&owner).done()),
                    "ListQueuedOwners" => {
                        let list: Vec<String> = match self.names.get(name) {
                            Some(l) => l.iter().map(|o| unique(o.peer)).collect(),
                            None => vec![owner],
                        };
                        self.answer(from, m, "as", w().strings(list.iter().map(|s| &**s)).done());
                    }
                    "GetConnectionUnixUser" => self.answer(from, m, "u", w().u32(peer.0).done()),
                    "GetConnectionUnixProcessID" => self.answer(from, m, "u", w().u32(peer.1).done()),
                    _ => {
                        let list = [("UnixUserID", peer.0), ("ProcessID", peer.1)];
                        self.answer(from, m, "a{sv}", w().numbers(&list).done());
                    }
                }
            }
            _ => self.unknown_method(from, m),
        }
    }

    fn become_monitor(&mut self, from: u32, m: &Message) {
        let Some(rules) = m.argument(0) else {
            return self.refuse(from, m, INVALID, "BecomeMonitor expects an array of match rules");
        };
        let Some(flags) = m.argument(1).and_then(|v| v.number()) else {
            return self.refuse(from, m, INVALID, "BecomeMonitor expects flags");
        };
        if flags != 0 {
            return self.refuse(from, m, INVALID, "BecomeMonitor flags must be zero");
        }
        let crate::wire::Any::List(rules) = rules else {
            return self.refuse(from, m, INVALID, "BecomeMonitor expects an array of match rules");
        };
        if rules.len() > MAX_EACH {
            return self.refuse(from, m, LIMITS, "Too many monitor match rules");
        }
        let mut parsed = Vec::with_capacity(rules.len());
        for value in rules {
            let crate::wire::Any::Text(text) = value else {
                return self.refuse(from, m, INVALID, "Monitor match rules must be strings");
            };
            let Some(rule) = Rule::parse(&text) else {
                return self.refuse(from, m, "org.freedesktop.DBus.Error.MatchRuleInvalid", &text);
            };
            parsed.push((text, rule));
        }

        // Reply before changing the connection to receive-only monitor mode.
        self.answer(from, m, "", vec![]);
        let name = unique(from);
        if let Some(peer) = self.peers.get_mut(&from) {
            peer.monitor = true;
            peer.said_hello = false;
            peer.rules = parsed;
        }
        self.owner_changed(&name, Some(from), None);
        let owned: Vec<String> = self
            .names
            .iter()
            .filter(|(_, owners)| owners.iter().any(|owner| owner.peer == from))
            .map(|(name, _)| name.clone())
            .collect();
        for name in owned {
            self.give_up(from, &name);
        }
    }

    fn observe(&mut self, from: u32, m: &Message) {
        if !self.peers.values().any(|peer| peer.monitor) {
            return;
        }
        let texts = m.texts();
        let sender = |name: &str| name == m.sender || m.sender != DRIVER && self.find(name) == Some(from);
        let bytes = m.encode();
        let out: Vec<_> = self
            .peers
            .iter()
            .filter(|(_, peer)| {
                peer.monitor
                    && (m.expects == 0 || peer.handles)
                    && peer.rules.iter().any(|(_, rule)| rule.fits(m, &sender, &texts))
            })
            .map(|(id, _)| (*id, bytes.clone(), m.handles.clone()))
            .collect();
        self.out.extend(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(to: &str, member: &str, serial: u32, signature: &str, body: Vec<u8>) -> Message {
        Message {
            kind: CALL,
            serial,
            path: "/a".into(),
            interface: if to == DRIVER { DRIVER.into() } else { "a.b".into() },
            member: member.into(),
            destination: to.into(),
            signature: signature.into(),
            body,
            ..Default::default()
        }
    }

    fn text(t: &str) -> Vec<u8> {
        Writer::default().string(t).done()
    }

    /// What was sent, and to whom.
    fn sent(b: &mut Broker) -> Vec<(u32, Message)> {
        std::mem::take(&mut b.out).iter().map(|(to, m, _)| (*to, Message::parse(m).unwrap())).collect()
    }

    fn with(peers: u32) -> Broker {
        let mut b = Broker::new("0123", &["our.Service"], &["our.Ear"]);
        for p in 1..=peers {
            b.join(p, 1000, 50);
            assert!(b.receive(p, call(DRIVER, "Hello", 1, "", vec![])));
        }
        sent(&mut b);
        b
    }

    fn request(b: &mut Broker, peer: u32, flags: u32) -> u32 {
        let body = Writer::default().string("x.y").u32(flags).done();
        b.receive(peer, call(DRIVER, "RequestName", 5, "su", body));
        let (_, m) = sent(b).into_iter().find(|(to, m)| *to == peer && m.kind == REPLY).unwrap();
        m.arguments().u32().unwrap()
    }

    #[test]
    fn names() {
        let mut b = with(3);
        assert_eq!(request(&mut b, 1, 0), 1);
        assert_eq!(request(&mut b, 1, 1), 4);
        // Allows it, but nobody asks to replace.
        assert_eq!(request(&mut b, 2, 4), 3);
        assert_eq!(request(&mut b, 2, 0), 2);
        assert_eq!(request(&mut b, 3, 2), 1);
        assert_eq!(b.find("x.y"), Some(3));
        b.leave(3);
        assert_eq!(b.find("x.y"), Some(1));
        let told: Vec<(u32, String)> = sent(&mut b).into_iter().map(|(to, m)| (to, m.member)).collect();
        assert_eq!(told, [(1, "NameAcquired".into())]);
        // Ours can't be taken.
        let body = Writer::default().string("our.Service").u32(2 | 4).done();
        b.receive(1, call(DRIVER, "RequestName", 6, "su", body));
        assert_eq!(sent(&mut b)[0].1.arguments().u32().unwrap(), 3);
    }

    #[test]
    fn calls() {
        let mut b = with(3);
        let forged = Message { sender: ":1.3".into(), ..call(":1.2", "Do", 7, "", vec![]) };
        b.receive(1, forged);
        let got = sent(&mut b);
        assert_eq!((got[0].0, &*got[0].1.sender), (2, ":1.1"));
        // An answer from someone who wasn't asked goes nowhere.
        let reply = Message { kind: REPLY, serial: 2, reply_to: 7, destination: ":1.1".into(), ..Default::default() };
        b.receive(3, reply.clone());
        assert_eq!(sent(&mut b).len(), 0);
        b.receive(2, reply.clone());
        assert_eq!(sent(&mut b)[0].0, 1);
        // Only one answer counts.
        b.receive(2, reply);
        assert_eq!(sent(&mut b).len(), 0);
        // The other side leaves instead of answering.
        b.receive(1, call(":1.2", "Do", 8, "", vec![]));
        sent(&mut b);
        b.leave(2);
        let got = sent(&mut b);
        assert_eq!((got[0].0, got[0].1.kind, got[0].1.reply_to), (1, ERROR, 8));
        for (to, error) in [(":1.2", NO_OWNER), (":1.02", NO_OWNER), (":x", NO_OWNER)] {
            b.receive(1, call(to, "Do", 9, "", vec![]));
            assert_eq!(sent(&mut b)[0].1.error, error, "{to}");
        }
    }

    #[test]
    fn calls_that_start_services() {
        let mut b = with(3);
        let polite = Message { flags: NO_AUTO_START, ..call("x.y", "Do", 9, "", vec![]) };
        b.receive(1, polite);
        assert_eq!((&*sent(&mut b)[0].1.error, b.wanted.len()), (NO_SERVICE, 0));
        b.receive(1, call("x.y", "Do", 10, "", vec![]));
        b.receive(3, call("x.y", "Do", 11, "", vec![]));
        let body = Writer::default().string("x.y").u32(0).done();
        b.receive(1, call(DRIVER, "StartServiceByName", 12, "su", body));
        assert_eq!(sent(&mut b).len(), 0);
        let wanted = std::mem::take(&mut b.wanted);
        assert!(wanted.len() == 3 && wanted.iter().all(|(_, m)| b.wanted_name(m) == "x.y"));
        assert_eq!(request(&mut b, 2, 0), 1);
        // One has left without waiting.
        b.leave(3);
        sent(&mut b);
        wanted.into_iter().for_each(|(from, m)| b.deliver_late(from, m));
        let got: Vec<_> = sent(&mut b).into_iter().map(|(to, m)| (to, m.kind, m.serial.max(m.reply_to))).collect();
        assert_eq!((got[0], got[1].0, got[1].1, got.len()), ((2, CALL, 10), 1, REPLY, 2));
    }

    #[test]
    fn our_own_calls() {
        let mut b = with(2);
        let ask = |b: &mut Broker| b.call(1, "/a", ("a.b", "Do"), "", vec![]);
        let (first, second) = (ask(&mut b), ask(&mut b));
        let got = sent(&mut b);
        assert_eq!((got[0].0, &*got[0].1.sender, got[1].1.serial), (1, ":1.0", second));
        let reply =
            |n| Message { kind: REPLY, serial: 2, reply_to: n, destination: ":1.0".into(), ..Default::default() };
        // Not from someone else, and not twice.
        for (from, n) in [(2, first), (1, first), (1, first), (1, 999)] {
            b.receive(from, reply(n));
        }
        assert_eq!(b.answers.iter().map(|a| (a.0, a.1.kind)).collect::<Vec<_>>(), [(first, REPLY)]);
        b.leave(1);
        assert_eq!((b.answers[1].0, b.answers[1].1.kind), (second, ERROR));
        for interface in ["our.Ear", "a.b"] {
            let m = Message { kind: SIGNAL, interface: interface.into(), ..call("", "Sig", 3, "", vec![]) };
            b.receive(2, m);
        }
        assert_eq!(b.heard.iter().map(|h| (h.0, &*h.1.interface)).collect::<Vec<_>>(), [(2, "our.Ear")]);
    }

    #[test]
    fn handles() {
        let mut b = with(2);
        let body = Writer::default().u32(0).done();
        let m = Message { expects: 1, ..call(":1.2", "Do", 7, "h", body) };
        b.receive(1, m.clone());
        assert_eq!(sent(&mut b)[0].1.error, NOT_SUPPORTED);
        // Nothing is left to wait for.
        assert!(b.waiting.is_empty());
        b.takes_handles(2);
        b.receive(1, m.clone());
        assert_eq!(sent(&mut b)[0].0, 2);
        // The one who asked can't take the answer.
        let reply =
            Message { kind: REPLY, serial: 2, reply_to: 7, destination: ":1.1".into(), path: String::new(), ..m };
        b.receive(2, reply);
        let got = sent(&mut b);
        assert_eq!((got[0].0, &*got[0].1.error, got[0].1.reply_to), (1, NOT_SUPPORTED, 7));
    }

    #[test]
    fn signals() {
        let mut b = with(3);
        for (peer, rule) in [(2, "type='signal',interface='a.b',arg0='yes'"), (3, "sender='x.y',path_namespace='/a'")] {
            b.receive(peer, call(DRIVER, "AddMatch", 2, "s", text(rule)));
        }
        request(&mut b, 1, 0);
        let mut to = |argument, path: &str| {
            let m = Message {
                kind: SIGNAL,
                path: path.into(),
                destination: String::new(),
                ..call("", "Sig", 3, "s", text(argument))
            };
            b.receive(1, Message { interface: "a.b".into(), ..m });
            sent(&mut b).iter().map(|s| s.0).collect::<Vec<_>>()
        };
        assert_eq!(to("yes", "/a/c"), [2, 3]);
        assert_eq!(to("no", "/a"), [3]);
        assert_eq!(to("yes", "/ab"), [2]);
    }

    #[test]
    fn rules() {
        let r = Rule::parse(r"member='a,b',path=/x,arg2='it'\''s'").unwrap();
        assert_eq!((r.member.as_deref(), r.path.as_deref()), (Some("a,b"), Some("/x")));
        assert_eq!(r.arguments, [(2, "it's".to_string())]);
        assert!(Rule::parse("").is_some());
        assert!(["type", "type='x'", "member='a"].iter().all(|t| Rule::parse(t).is_none()));
    }

    #[test]
    fn hello_comes_first() {
        let mut b = Broker::new("0", &[], &[]);
        b.join(1, 0, 0);
        assert!(!b.receive(1, call(DRIVER, "ListNames", 1, "", vec![])));
    }
}
