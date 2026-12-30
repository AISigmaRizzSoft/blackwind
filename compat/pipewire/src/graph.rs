// SPDX-License-Identifier: MIT
//! What there is in PipeWire, and keeping apps from the microphones and speakers that they may not use.
//!
//! PipeWire connects an app's stream only to a device that the app can see, and cuts it off once it can't. So a device
//! is hidden from an app to hold it back. The stream goes to a device of ours then, where nobody hears anything and
//! there is nothing to hear, as many apps stop when their sound goes nowhere. Which stream goes where is up to
//! WirePlumber, and it takes wishes.
use crate::pod::{Dict, Pod, Writer};
use crate::wire::{Event, Wire, BIND, CORE, REGISTRY};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub const MICROPHONE: &str = "microphone";
pub const SOUND: &str = "sound";

const CLIENT: &str = "PipeWire:Interface:Client";
const NODE: &str = "PipeWire:Interface:Node";
const LINK: &str = "PipeWire:Interface:Link";
const METADATA: &str = "PipeWire:Interface:Metadata";
/// The versions of these that we know
const VERSION: u32 = 3;

const CREATE_OBJECT: u8 = 6;
const GET_PERMISSIONS: u8 = 3;
const UPDATE_PERMISSIONS: u8 = 4;
const SET_PROPERTY: u8 = 1;

const BOUND_ID: u8 = 5;
const REMOVE_ID: u8 = 4;
const GLOBAL: u8 = 0;
const GLOBAL_REMOVE: u8 = 1;
const PERMISSIONS: u8 = 1;

/// In a list of permissions, this is for all that isn't in it.
const REST: u32 = u32::MAX;
/// To read, write, call and change something
const ALL: u32 = 0o710;

/// How often to look whether a stream is connected
const TRIES: u32 = 6;

/// The state of a node that something flows through
const RUNNING: u32 = 3;
/// How long an app has to record before it counts. Wine, for example, opens each microphone for a moment to see what kind
/// it is, for any program that plays sound.
const LASTS: Duration = Duration::from_millis(500);

/// The wish for where a stream goes
const TARGET: &str = "target.object";

/// What one of our objects is, with the number that PipeWire has for it
#[derive(Clone, Copy, PartialEq)]
enum Object {
    Client(u32),
    Node(u32),
    Metadata(u32),
    Silence,
}

/// How sure it is that a client does something
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Need {
    /// It has a stream for it, or for something else that looks alike.
    Maybe,
    /// It did it at least for a moment.
    Began,
    /// It means it.
    Lasts,
}

#[derive(Default)]
pub struct Client {
    object: u32,
    pub about: Dict,
    /// Whose it is. None if that isn't known yet, or it isn't from this session.
    pub process: Option<u32>,
    /// As it was without us
    permissions: BTreeMap<u32, u32>,
    hidden: BTreeSet<u32>,
}

#[derive(Default)]
struct Node {
    class: String,
    client: Option<u32>,
    serial: String,
    /// Whether it listens to what the computer plays, not to a microphone. Only for those that record.
    hears_sound: Option<bool>,
    /// The rest is only known for streams that record, too. Whether it does so now, and since when, and if it ever did.
    runs: bool,
    since: Option<Instant>,
    has_run: bool,
}

#[derive(Default)]
pub struct Graph {
    objects: BTreeMap<u32, (u32, String)>,
    pub clients: BTreeMap<u32, Client>,
    nodes: BTreeMap<u32, Node>,
    /// From one node to another
    links: BTreeMap<u32, (u32, u32)>,
    /// Our object for the wishes, if there are any
    wishes: Option<u32>,
    targets: BTreeMap<u32, String>,
    /// Streams that go to our device, and where they would go otherwise
    moved: BTreeMap<u32, Option<String>>,
    /// Streams that should be connected again by now, and how often to look at them
    unsettled: BTreeMap<u32, u32>,
    asked_for_silence: bool,
    silence: Option<u32>,
    /// Clients that have something new, so what they need has to be looked at again
    pub fresh: BTreeSet<u32>,
}

bw_abi::keep!(struct Client { object, about, process, permissions, hidden });
bw_abi::keep!(struct Node { class, client, serial, hears_sound, runs = true, since = None, has_run = true });
bw_abi::keep!(struct Graph { objects, clients, nodes, links, wishes, targets, moved, unsettled = BTreeMap::new(), asked_for_silence, silence, fresh });

impl Object {
    /// It is kept as a word, as later versions may have others.
    fn keep(self) -> (u32, String) {
        let (n, word) = match self {
            Object::Client(n) => (n, "client"),
            Object::Node(n) => (n, "node"),
            Object::Metadata(n) => (n, "metadata"),
            Object::Silence => (0, "silence"),
        };
        (n, word.into())
    }

    fn of((n, word): &(u32, String)) -> Option<Object> {
        Some(match word.as_str() {
            "client" => Object::Client(*n),
            "node" => Object::Node(*n),
            "metadata" => Object::Metadata(*n),
            "silence" => Object::Silence,
            _ => return None,
        })
    }
}

impl Node {
    /// Whether a device is for this. Some are for both.
    fn is_for(&self, what: &str) -> bool {
        let is = |c: &str| self.class.strip_prefix(c).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        is("Audio/Duplex") || is(if what == SOUND { "Audio/Sink" } else { "Audio/Source" })
    }

    /// What a stream of an app is for.
    fn needs(&self) -> Option<&'static str> {
        match self.class.as_str() {
            "Stream/Output/Audio" => Some(SOUND),
            "Stream/Input/Audio" if self.hears_sound != Some(true) => Some(MICROPHONE),
            _ => None,
        }
    }

    fn records(&self) -> bool {
        self.class == "Stream/Input/Audio"
    }

    /// That is, not whether it will turn out to listen to what the computer plays.
    fn is_certain(&self) -> bool {
        !self.records() || self.hears_sound.is_some()
    }

    fn need(&self) -> Need {
        match self.since {
            _ if !self.records() => Need::Lasts,
            _ if !self.is_certain() || !self.has_run => Need::Maybe,
            Some(since) if since.elapsed() >= LASTS => Need::Lasts,
            _ => Need::Began,
        }
    }
}

impl Graph {
    fn bind(&mut self, wire: &mut Wire, global: u32, kind: &str, as_what: Object) -> u32 {
        let object = wire.new_object();
        wire.send(REGISTRY, BIND, Writer::default().number(global).text(kind).number(VERSION).number(object));
        self.objects.insert(object, as_what.keep());
        object
    }

    pub fn take(&mut self, wire: &mut Wire, e: &Event) {
        let body = &e.body;
        match (e.object, e.what) {
            (CORE, BOUND_ID) => {
                let of = body.at(0).id().and_then(|o| self.objects.get(&o)).and_then(Object::of);
                if of == Some(Object::Silence) {
                    self.silence = body.at(1).id();
                }
            }
            (CORE, REMOVE_ID) => drop(body.at(0).id().and_then(|o| self.objects.remove(&o))),
            (REGISTRY, GLOBAL) => self.appeared(wire, body),
            (REGISTRY, GLOBAL_REMOVE) => drop(body.at(0).id().map(|n| self.left(n))),
            (object, what) => match (self.objects.get(&object).and_then(Object::of), what) {
                (Some(Object::Client(n)), 0) => {
                    let about = body.at(2).dict();
                    if let Some(c) = self.clients.get_mut(&n).filter(|_| !about.is_empty()) {
                        c.about = about;
                        self.fresh.insert(n);
                    }
                }
                (Some(Object::Client(n)), PERMISSIONS) => self.permitted(n, body.counted(1)),
                (Some(Object::Node(n)), 0) => {
                    let about = body.at(8).dict();
                    if let Some(node) = self.nodes.get_mut(&n) {
                        node.runs = body.at(6).id() == Some(RUNNING);
                        if !about.is_empty() {
                            node.hears_sound = Some(about.get("stream.capture.sink").is_some_and(|v| v == "true"));
                        }
                    }
                }
                (Some(Object::Metadata(_)), 0) => self.wished(body),
                _ => {}
            },
        }
    }

    fn appeared(&mut self, wire: &mut Wire, body: &Pod) {
        let (Some(n), Some(kind)) = (body.at(0).id(), body.at(2).text()) else { return };
        let about = body.at(4).dict();
        let number = |k: &str| about.get(k).and_then(|v| v.parse().ok());
        let text = |k: &str| about.get(k).cloned().unwrap_or_default();
        match kind {
            CLIENT => {
                let object = self.bind(wire, n, kind, Object::Client(n));
                self.clients.insert(n, Client { object, ..Default::default() });
            }
            NODE => {
                let node = Node {
                    class: text("media.class"),
                    client: number("client.id"),
                    serial: text("object.serial"),
                    ..Default::default()
                };
                if node.records() {
                    self.bind(wire, n, kind, Object::Node(n));
                }
                if node.needs().is_some() {
                    self.fresh.extend(node.client);
                }
                self.nodes.insert(n, node);
            }
            LINK => {
                if let (Some(from), Some(to)) = (number("link.output.node"), number("link.input.node")) {
                    self.links.insert(n, (from, to));
                }
            }
            METADATA if text("metadata.name") == "default" => {
                self.wishes = Some(self.bind(wire, n, kind, Object::Metadata(n)));
            }
            _ => {}
        }
    }

    fn left(&mut self, n: u32) {
        self.clients.remove(&n);
        self.links.remove(&n);
        self.targets.remove(&n);
        self.moved.remove(&n);
        self.unsettled.remove(&n);
        if self.nodes.remove(&n).is_some() {
            self.clients.values_mut().for_each(|c| {
                c.hidden.remove(&n);
                c.permissions.remove(&n);
            });
        }
        if self.silence == Some(n) {
            (self.silence, self.asked_for_silence) = (None, false);
        }
        let metadata = |o: &(u32, String)| Object::of(o) == Some(Object::Metadata(n));
        if self.wishes.and_then(|w| self.objects.get(&w)).is_some_and(metadata) {
            self.wishes = None;
            self.targets.clear();
            self.moved.clear();
            self.unsettled.clear();
        }
    }

    /// What a client could do when we asked.
    fn permitted(&mut self, client: u32, list: &[Pod]) {
        let nodes = &self.nodes;
        let Some(c) = self.clients.get_mut(&client) else { return };
        for one in list.chunks_exact(2) {
            let (Some(n), Some(may)) = (one[0].id(), one[1].id()) else { continue };
            let is_device = nodes.get(&n).is_some_and(|d| d.is_for(SOUND) || d.is_for(MICROPHONE));
            if may == 0 && is_device {
                // By us, maybe before this program had to start again.
                c.hidden.insert(n);
            } else if may != u32::MAX {
                c.permissions.insert(n, may);
            }
        }
    }

    /// Somebody wants a stream to go somewhere, or doesn't any more.
    fn wished(&mut self, body: &Pod) {
        let Some(stream) = body.at(0).id() else { return };
        if body.at(1).text().is_some_and(|key| key != TARGET) {
            return;
        }
        match body.at(3).text() {
            Some(to) => self.targets.insert(stream, to.into()),
            None => self.targets.remove(&stream),
        };
    }

    fn wish(&mut self, wire: &mut Wire, stream: u32, to: Option<&str>) {
        let Some(wishes) = self.wishes else { return };
        let body = Writer::default().number(stream).text(TARGET).maybe(to.map(|_| "Spa:Id")).maybe(to);
        wire.send(wishes, SET_PROPERTY, body);
        match to {
            Some(to) => self.targets.insert(stream, to.into()),
            None => self.targets.remove(&stream),
        };
    }

    /// Look at what runs now. What only did so between two looks doesn't count.
    pub fn watch(&mut self) {
        for node in self.nodes.values_mut().filter(|n| n.records()) {
            node.since = node.runs.then(|| node.since.unwrap_or_else(Instant::now));
            node.has_run |= node.runs;
        }
    }

    /// When a stream will have run for long enough to count
    pub fn next_look(&self) -> Option<Instant> {
        self.nodes.values().filter(|n| n.need() == Need::Began).filter_map(|n| n.since).min().map(|s| s + LASTS)
    }

    /// What a client does that the user may not want.
    pub fn needs(&self, client: u32) -> BTreeMap<&'static str, Need> {
        let mut all = BTreeMap::new();
        let mut add = |what, need: Need| {
            let n = all.entry(what).or_insert(need);
            *n = need.max(*n);
        };
        for node in self.nodes.values().filter(|n| n.client == Some(client)) {
            if let Some(what) = node.needs() {
                add(what, node.need());
            }
        }
        // Some connect without a stream, or say something else about it than what it does.
        let is_its = |n: &u32| self.nodes.get(n).is_some_and(|n| n.client == Some(client));
        let is_device = |n: &u32, what| Some(*n) != self.silence && self.nodes.get(n).is_some_and(|n| n.is_for(what));
        for (from, to) in self.links.values() {
            if is_its(to) && is_device(from, MICROPHONE) {
                add(MICROPHONE, self.nodes[to].need());
            }
            if is_its(from) && is_device(to, SOUND) {
                add(SOUND, Need::Lasts);
            }
        }
        all
    }

    /// Ask what a client can do by now. It may have less than others for reasons of its own.
    pub fn ask_permissions(&self, wire: &mut Wire, client: u32) {
        if let Some(c) = self.clients.get(&client) {
            wire.send(c.object, GET_PERMISSIONS, Writer::default().number(0).number(i32::MAX as u32));
        }
    }

    /// Hide what a client is denied, and show the rest.
    pub fn hold_back(&mut self, wire: &mut Wire, client: u32, denied: &[&str]) {
        let is_denied = |(n, d): &(&u32, &Node)| {
            Some(**n) != self.silence && d.client != Some(client) && denied.iter().any(|what| d.is_for(what))
        };
        let wanted: BTreeSet<u32> = self.nodes.iter().filter(is_denied).map(|(n, _)| *n).collect();
        if self.clients.get(&client).is_none_or(|c| c.hidden == wanted) {
            return;
        }
        if self.clients[&client].hidden.is_empty() {
            self.ask_permissions(wire, client);
        }
        let c = self.clients.get_mut(&client).expect("it is there");
        let before = |n| *c.permissions.get(&n).or(c.permissions.get(&REST)).unwrap_or(&ALL);
        let hide = wanted.difference(&c.hidden).map(|n| (*n, 0));
        let changes: Vec<(u32, u32)> = hide.chain(c.hidden.difference(&wanted).map(|n| (*n, before(*n)))).collect();
        let body = Writer::default().number(changes.len() as u32);
        let body = changes.iter().fold(body, |b, (n, may)| b.number(*n).number(*may));
        wire.send(c.object, UPDATE_PERMISSIONS, body);
        c.hidden = wanted;
    }

    /// Send streams of clients that are held back to our device, and others back to where they were.
    pub fn redirect(&mut self, wire: &mut Wire, denied: &BTreeMap<u32, Vec<&'static str>>) {
        let is_denied = |n: &Node| {
            let list = n.client.and_then(|c| denied.get(&c));
            n.is_certain() && n.needs().is_some_and(|what| list.is_some_and(|l| l.contains(&what)))
        };
        let streams: BTreeSet<u32> = self.nodes.iter().filter(|(_, n)| is_denied(n)).map(|(n, _)| *n).collect();
        if !streams.is_empty() && !self.asked_for_silence && self.wishes.is_some() {
            self.make_silence(wire);
        }
        let Some(silence) = self.silence.and_then(|s| self.nodes.get(&s)).map(|n| n.serial.clone()) else { return };
        for n in &streams {
            let now = self.targets.get(n).cloned();
            if now.as_ref() != Some(&silence) {
                self.wish(wire, *n, Some(&silence));
                self.unsettled.insert(*n, TRIES);
                self.moved.insert(*n, now);
            }
        }
        // WirePlumber remembers where an app's streams went, so some come here without us.
        let stray = self.targets.iter().filter(|(n, to)| **to == silence && !streams.contains(n));
        for n in stray.map(|(n, _)| *n).collect::<Vec<_>>() {
            let before = self.moved.remove(&n).flatten();
            self.wish(wire, n, before.as_deref());
            self.unsettled.insert(n, TRIES);
        }
    }

    pub fn is_settled(&self) -> bool {
        self.unsettled.is_empty()
    }

    /// WirePlumber sometimes fails to connect a stream that has just moved, and doesn't try again before something else
    /// happens. So wish for the same once more.
    pub fn settle(&mut self, wire: &mut Wire) {
        let connected: BTreeSet<u32> = self.links.values().flat_map(|(from, to)| [*from, *to]).collect();
        self.unsettled.retain(|n, tries| {
            *tries -= 1;
            *tries > 0 && !connected.contains(n)
        });
        for n in self.unsettled.keys().copied().collect::<Vec<_>>() {
            let now = self.targets.get(&n).cloned();
            // It has to be another wish in between. This one is for the usual place.
            self.wish(wire, n, now.is_none().then_some("-1"));
            self.wish(wire, n, now.as_deref());
        }
    }

    fn make_silence(&mut self, wire: &mut Wire) {
        let object = wire.new_object();
        let about = [
            ("factory.name", "support.null-audio-sink"),
            ("node.name", "blackwind.silence"),
            ("node.description", "Silence, for apps that may not use sound"),
            // Not one that is left out of lists of devices: apps that were made for PulseAudio would wait forever for
            // their stream to begin.
            ("media.class", "Audio/Sink"),
            ("audio.position", "[ FL FR ]"),
            // Nobody should get to it by being the best one left.
            ("priority.session", "-10000"),
        ];
        let body = Writer::default().text("adapter").text(NODE).number(VERSION).dict(&about).number(object);
        wire.send(CORE, CREATE_OBJECT, body);
        self.objects.insert(object, Object::Silence.keep());
        self.asked_for_silence = true;
    }
}
