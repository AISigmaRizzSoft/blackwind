// SPDX-License-Identifier: MIT
//! Has PipeWire keep to what the user lets apps do: use the microphone, and play sound.
//!
//!     bw-pipewire
//!
//! PipeWire isn't ours. It runs before the session and goes on after it, and in a session in a window it is the one of
//! the desktop around it. So this program only looks after apps of this session, and leaves the others alone.
//!
//! It is only for as long as we have no sound service of our own. That one can ask systemb for these permissions
//! itself, and nothing else in BlackWind knows about PipeWire.
mod graph;
mod pod;
mod wire;

use bwbus::{map, until_session_ends, Bus, Call, May, Permits, Value, HAND_OVER, SYSTEMB};
use bwos::{wait, Wait};
use graph::{Client, Graph, Need};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Result};
use std::time::{Duration, Instant};
use wire::Wire;

/// How often to look whether PipeWire is there.
const RETRY: Duration = Duration::from_secs(2);
/// How long a stream may take to be connected again
const SETTLES: Duration = Duration::from_millis(400);

#[derive(Default)]
struct Keeper {
    wire: Option<Wire>,
    graph: Graph,
    permits: Permits,
    /// What was decided for a process, or None as long as the user is being asked
    decided: BTreeMap<(u32, String), Option<bool>>,
    /// Where the user would have to be asked, but there is no need yet
    open: BTreeSet<(u32, String)>,
    /// A number for each process that an answer of the user is for. The system uses its own again.
    numbers: BTreeMap<u32, u32>,
    last: u32,
    /// When to look whether all streams are connected
    look: Option<Instant>,
}

/// All that the next version of this program has to know.
struct Whole {
    bus: Bus,
    /// By which systemb has asked for it.
    call: Call,
    keeper: Keeper,
}

bw_abi::keep!(struct Keeper { wire, graph, permits, decided, open = BTreeSet::new(), numbers, last, look = None });
bw_abi::keep!(struct Whole { bus, call, keeper });

/// The process that a client is for. Apps that were made for PulseAudio reach PipeWire through a program that speaks for
/// them, and it only knows what they say about themselves.
fn process_of(client: &Client) -> Option<u32> {
    let number = |k: &str| client.about.get(k).and_then(|v| v.parse::<u32>().ok()).filter(|p| *p > 0);
    let direct = number("pipewire.sec.pid")?;
    let is_other = client.about.get("client.api").is_some_and(|a| a == "pipewire-pulse")
        && bwos::program_of(direct)
            .is_some_and(|p| p.file_name().is_some_and(|f| f.as_encoded_bytes().starts_with(b"pipewire")));
    if !is_other {
        return Some(direct);
    }
    // In a Flatpak, processes have other numbers.
    match client.about.get("pipewire.access.portal.app_id").filter(|p| !p.is_empty()) {
        Some(package) => bwos::process_in(package),
        None => number("application.process.id"),
    }
}

impl Keeper {
    /// Whether a process is from this session.
    fn is_ours(bus: &mut Bus, process: u32) -> Result<bool> {
        match bus.call(SYSTEMB, "who-is", map([("process", i64::from(process).into())]), &[]) {
            Ok((v, _)) => Ok(v.get("id").and_then(Value::str).is_some_and(|id| !id.is_empty())),
            Err(e) if e.kind() == ErrorKind::Other => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Answers for processes that have ended aren't for others that get their numbers.
    fn forget_ended(&mut self) {
        let Keeper { permits, decided, open, numbers, .. } = self;
        numbers.retain(|process, number| {
            let is_there = bwos::program_of(*process).is_some();
            if !is_there {
                permits.forget(*number);
                decided.retain(|(p, _), _| p != process);
                open.retain(|(p, _)| p != process);
            }
            is_there
        });
    }

    fn follow(&mut self, bus: &mut Bus) -> Result<()> {
        for client in std::mem::take(&mut self.graph.fresh) {
            let Some(c) = self.graph.clients.get(&client).filter(|c| !c.about.is_empty()) else { continue };
            let process = match c.process {
                Some(p) => p,
                None => {
                    let Some(p) = process_of(c) else { continue };
                    if !Keeper::is_ours(bus, p)? {
                        continue;
                    }
                    self.forget_ended();
                    self.graph.clients.get_mut(&client).expect("it is there").process = Some(p);
                    if let Some(wire) = &mut self.wire {
                        self.graph.ask_permissions(wire, client);
                    }
                    p
                }
            };
            // It may be that nobody could be asked the last time.
            self.decided.retain(|(p, _), d| *p != process || *d != Some(false));
        }
        let Some(wire) = &mut self.wire else { return Ok(()) };
        let clients: Vec<(u32, u32)> = self.graph.clients.iter().filter_map(|(n, c)| Some((*n, c.process?))).collect();
        let mut denied = BTreeMap::new();
        self.graph.watch();
        for (client, process) in clients {
            let needs = self.graph.needs(client);
            for (what, need) in &needs {
                let key = (process, what.to_string());
                if !self.decided.contains_key(&key) {
                    if *need < Need::Lasts && self.open.contains(&key) {
                        continue;
                    }
                    let number = *self.numbers.entry(process).or_insert_with(|| {
                        self.last += 1;
                        self.last
                    });
                    let may = if *need < Need::Lasts {
                        let Some(may) = self.permits.is_decided(bus, number, process, what)? else {
                            self.open.insert(key);
                            continue;
                        };
                        Some(may)
                    } else {
                        match self.permits.may(bus, number, process, what)? {
                            May::Yes => Some(true),
                            May::No => Some(false),
                            May::Wait => None,
                        }
                    };
                    self.decided.insert(key, may);
                }
            }
            // What was denied once stays hidden, so that the next stream doesn't get anything at first.
            let holds = |what: &&str| match self.decided.get(&(process, what.to_string())) {
                Some(may) => *may != Some(true),
                None => needs.get(*what).is_some_and(|n| *n >= Need::Began),
            };
            let list: Vec<&str> = [graph::MICROPHONE, graph::SOUND].into_iter().filter(holds).collect();
            self.graph.hold_back(wire, client, &list);
            denied.insert(client, list);
        }
        self.graph.redirect(wire, &denied);
        if self.look.is_some_and(|l| l <= Instant::now()) {
            self.look = None;
            self.graph.settle(wire);
        }
        if self.graph.is_settled() {
            self.look = None;
        } else if self.look.is_none() {
            self.look = Some(Instant::now() + SETTLES);
        }
        Ok(())
    }

    /// PipeWire is there, or not any more.
    fn exchange(&mut self, bus: &mut Bus, has_news: bool) -> Result<()> {
        if self.wire.is_none() {
            self.wire = Wire::connect().ok();
        }
        if let Some(wire) = self.wire.as_mut().filter(|_| has_news) {
            match wire.receive() {
                Ok(events) => events.iter().for_each(|e| self.graph.take(wire, e)),
                Err(_) => (self.wire, self.graph) = Default::default(),
            }
        }
        self.follow(bus)?;
        if self.wire.as_mut().is_some_and(|w| w.flush().is_err()) {
            (self.wire, self.graph) = Default::default();
        }
        Ok(())
    }

    fn patience(&self) -> Option<Duration> {
        let next = self.look.into_iter().chain(self.graph.next_look()).min();
        next.map(|l| l.saturating_duration_since(Instant::now()))
    }

    fn told(&mut self, call: &Call) {
        if self.permits.told(call) {
            self.decided.clear();
            self.open.clear();
        }
    }
}

fn serve(bus: &mut Bus, k: &mut Keeper) -> Result<Call> {
    let mut has_news = false;
    loop {
        let mut hands_over = None;
        loop {
            k.exchange(bus, std::mem::take(&mut has_news))?;
            // The last thing before waiting: some may have come in while we called others.
            let Some(call) = bus.next_call()? else { break };
            if call.member == HAND_OVER && call.from == SYSTEMB {
                hands_over = Some(call);
                continue;
            }
            bus.reply(&call, Ok((map([]), vec![])))?;
            k.told(&call);
        }
        if let Some(call) = hands_over {
            return Ok(call);
        }
        has_news = match &k.wire {
            Some(w) => wait(&[Wait::read(bus.source()), w.wait()], k.patience())?[1],
            None => {
                wait(&[Wait::read(bus.source())], Some(RETRY))?;
                false
            }
        };
    }
}

fn run(earlier: Option<Whole>) -> Result<()> {
    let (mut bus, mut k) = match earlier {
        Some(w) => {
            w.bus.took_over(&w.call)?;
            (w.bus, w.keeper)
        }
        None => {
            let mut bus = Bus::connect()?;
            bus.ready()?;
            (bus, Keeper::default())
        }
    };
    loop {
        let call = serve(&mut bus, &mut k)?;
        let all = Whole { bus, call, keeper: k };
        all.bus.hand_over(&all.call, &all)?;
        // It didn't work.
        (bus, k) = (all.bus, all.keeper);
    }
}

fn main() -> Result<()> {
    let earlier = bw_abi::take_over::<Whole>();
    until_session_ends(run(earlier))
}
