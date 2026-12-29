// SPDX-License-Identifier: MIT
//! The two ends of what a layer and the compositor share. The interface crate explains it all.
use bw_abi::Keepsake;
use bwos::gpu::Layout;
use bwos::{Access, Channel, Handle, Received, SharedMemory, Source};
use interface::abi::Asked;
use interface::wire::*;
use interface::{
    Area, Event, Gesture, Hold, Kind, Order, Paste, Record, Shape, Slot, MAX_CURSOR, MAX_ICON, MAX_LENT, MAX_WINDOWS,
    VERSION,
};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Error, ErrorKind, Result};

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidData, text)
}

fn check_version(m: &SharedMemory) -> Result<()> {
    match m.load(0) == MAGIC && m.load(1) == VERSION {
        true => Ok(()),
        false => Err(invalid("compositor speaks a different protocol version")),
    }
}

fn open_events(handle: Handle) -> Result<SharedMemory> {
    let events = SharedMemory::open(handle, Access::ReadOnly)?;
    check_version(&events)?;
    Ok(events)
}

fn request_bytes(kind: u32, id: u32, arg: u32) -> Vec<u8> {
    [kind, id, arg].iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The compositor's end of one layer.
pub struct Server {
    records: SharedMemory,
    events: SharedMemory,
    channel: Channel,
    head: u32,
    unsent_wake: bool,
    /// The layer doesn't know yet that events are in this memory.
    moved: bool,
}

impl Server {
    /// Create the memories, and the handles to give to the layer.
    pub fn new() -> Result<(Server, Vec<Handle>)> {
        let records = SharedMemory::create((HEADER + MAX_WINDOWS * RECORD) * 4)?;
        let events = SharedMemory::create((OFFERS_AT + Kind::ALL.len() * OFFER) * 4)?;
        for m in [&records, &events] {
            m.store(0, MAGIC);
            m.store(1, VERSION);
        }
        events.store(KNOWS_AT, KNOWS_KEYS);
        events.restrict_writes()?;
        let (channel, theirs) = Channel::pair()?;
        let handles = vec![records.handle()?, events.handle()?, theirs.into_handle()];
        Ok((Server { records, events, channel, head: 0, unsent_wake: false, moved: false }, handles))
    }

    /// For [`Server::resume`]: three handles, and where it was.
    pub fn numbers(&self) -> [i64; 4] {
        let memory = |m: &SharedMemory| m.parts().2;
        [memory(&self.records), memory(&self.events), bwos::number_of(&self.channel), self.head.into()]
    }

    /// In the next version of the compositor.
    pub fn resume(numbers: &[i64]) -> Result<Server> {
        let [records, events, channel, head] = *numbers else { return Err(invalid("not a layer")) };
        let [records, old, channel] = [records, events, channel].map(|n| unsafe { Handle::from_number(n) });
        let records = SharedMemory::open(records, Access::ReadOnly)?;
        // Nobody can open it for writing any more, not even we. So the layer has to get another one, where it finds
        // the same.
        let old = SharedMemory::open(old, Access::ReadOnly)?;
        if [&records, &old].iter().any(|m| m.load(0) != MAGIC || m.load(1) != VERSION) {
            return Err(invalid("layers speak a different protocol version"));
        }
        let mut words = vec![0; old.words()];
        old.copy_out(0, &mut words);
        let events = SharedMemory::create(words.len() * 4)?;
        events.copy_in(0, &words);
        events.store(KNOWS_AT, KNOWS_KEYS);
        events.restrict_writes()?;
        let channel = Channel::from_handle(channel);
        Ok(Server { records, events, channel, head: head as u32, unsent_wake: true, moved: true })
    }

    pub fn source(&self) -> &dyn Source {
        &self.channel
    }

    /// The next request, as it came.
    pub fn receive(&self) -> Result<Option<Asked>> {
        let (bytes, mut handles) = match self.channel.recv()? {
            Received::Message(b, h) => (b, h),
            Received::Empty => return Ok(None),
            Received::Closed => return Err(Error::new(ErrorKind::BrokenPipe, "disconnected")),
        };
        let (head, text) = bytes.split_at_checked(12).ok_or_else(|| invalid("bad request"))?;
        let head = words(head).try_into().map_err(|_| invalid("bad request"))?;
        if handles.len() > 1 {
            return Err(invalid("bad request"));
        }
        Ok(Some(Asked::new(head, text, handles.pop())))
    }

    /// Copy one record out. The contents are consistent but not checked.
    pub fn read(&self, window: usize) -> Slot {
        let at = HEADER + window * RECORD;
        for _ in 0..8 {
            let before = self.records.load(at);
            let copy: [u32; RECORD] = std::array::from_fn(|i| self.records.load(at + i));
            // Odd means a write is in progress.
            if before % 2 == 1 || self.records.load(at) != before {
                std::hint::spin_loop();
                continue;
            }
            return Record::unpack(&copy).map_or(Slot::Unused, Slot::Used);
        }
        Slot::Busy
    }

    /// Queue an event. False means the layer has stopped reading.
    ///
    /// Pointer movement is dropped for layers that are behind, so that they catch
    /// up sooner and have room for events that matter.
    #[must_use]
    pub fn push(&mut self, event: Event) -> bool {
        // The layer writes its position, so it may be nonsense.
        let waiting = self.head.wrapping_sub(self.records.load(2));
        if waiting >= EVENTS {
            return false;
        }
        if waiting >= EVENTS_BEHIND
            && matches!(
                event,
                Event::PointerMove { .. }
                    | Event::Motion { .. }
                    | Event::Gesture { what: Gesture::Turn { .. } | Gesture::Move(_), .. }
                    | Event::DragMove { .. }
                    | Event::Dragging { .. }
            )
        {
            return true;
        }
        let at = HEADER + (self.head % EVENTS) as usize * EVENT;
        for (i, w) in event.pack().into_iter().enumerate() {
            self.events.store(at + i, w);
        }
        self.head = self.head.wrapping_add(1);
        self.events.store(2, self.head);
        self.unsent_wake = true;
        true
    }

    /// Say what is offered now. Returns the same as [`Server::push`].
    #[must_use]
    pub fn offer(&mut self, kind: Kind, offer: u32, source: u32, formats: &str) -> bool {
        let mut length = formats.len().min(OFFER_BYTES);
        if length < formats.len() {
            // Only whole names.
            length = formats.as_bytes()[..length].iter().rposition(|b| *b == b'\n').unwrap_or(0);
        }
        let mut bytes = formats.as_bytes()[..length].to_vec();
        bytes.resize(length.next_multiple_of(4), 0);
        let at = OFFERS_AT + kind as usize * OFFER;
        self.events.store(at, 0);
        self.events.store(at + 1, length as u32);
        words(&bytes).into_iter().enumerate().for_each(|(i, w)| self.events.store(at + 2 + i, w));
        self.events.store(at, offer);
        self.push(Event::Offer { kind, offer, source })
    }

    /// Ask the layer for something it has offered. It gets nothing if it is too
    /// busy, and whoever wants the data sees the pipe close.
    pub fn paste(&self, kind: Kind, source: u32, format: &str, to: &Handle) {
        let mut bytes = request_bytes(PASTE, kind as u32, source);
        bytes.extend(format.as_bytes());
        let _ = self.channel.try_send(&bytes, &[to]);
    }

    /// Wake the layer if events were queued since the last call.
    pub fn flush(&mut self) {
        if self.moved && self.unsent_wake {
            let sent =
                self.events.handle().and_then(|h| self.channel.try_send(&request_bytes(EVENTS_HERE, 0, 0), &[&h]));
            // If there is no room, it will hear of it with a later event.
            self.moved = matches!(sent, Ok(false));
        }
        if std::mem::take(&mut self.unsent_wake) {
            // Full means earlier wakes are still unread, which is just as good.
            // Closed shows up in `next_request`.
            let _ = self.channel.try_send(&[1], &[]);
        }
    }
}

type Kept = VecDeque<(u32, Option<Keepsake>)>;

struct Lent {
    number: u32,
    /// Where the program has it.
    at: usize,
    there: Keepsake,
}

/// A layer's end.
pub struct Client {
    records: SharedMemory,
    events: SharedMemory,
    channel: Channel,
    tail: u32,
    pastes: VecDeque<Paste>,
    /// Graphics memory that the compositor knows, by number.
    lent: Vec<Lent>,
    last_lent: u32,
    /// What windows still show, by window and serial. See [`Client::keep`].
    kept: BTreeMap<u32, Kept>,
}

bw_abi::keep!(
    struct Client { records, events, channel, tail, last_lent }
    new { pastes: VecDeque::new(), lent: vec![], kept: BTreeMap::new() }
);

impl Client {
    pub fn resume(kept: bw_abi::Kept) -> Result<Client> {
        let client: Client = kept.open()?;
        check_version(&client.records)?;
        check_version(&client.events)?;
        Ok(client)
    }

    pub fn new(handles: Vec<Handle>) -> Result<Client> {
        let [records, events, channel]: [Handle; 3] =
            handles.try_into().map_err(|_| invalid("expected three handles"))?;
        let records = SharedMemory::open(records, Access::ReadWrite)?;
        check_version(&records)?;
        let events = open_events(events)?;
        Ok(Client {
            records,
            events,
            channel: Channel::from_handle(channel),
            tail: 0,
            pastes: VecDeque::new(),
            lent: vec![],
            last_lent: 0,
            kept: BTreeMap::new(),
        })
    }

    pub fn source(&self) -> &dyn Source {
        &self.channel
    }

    pub fn attach(&self, buffer: u32, memory: &SharedMemory) -> Result<()> {
        self.channel.send(&request_bytes(ATTACH, buffer, 0), &[&memory.handle()?])
    }

    pub fn detach(&self, buffer: u32) -> Result<()> {
        self.channel.send(&request_bytes(DETACH, buffer, 0), &[])
    }

    pub fn lent(&self, at: usize) -> Option<u32> {
        self.lent.iter().find(|l| l.at == at).map(|l| l.number)
    }

    pub fn lend_new(&mut self, at: usize, memory: &Handle, layout: Layout, there: Keepsake) -> Result<Option<u32>> {
        self.take_back()?;
        if self.lent.len() >= MAX_LENT {
            return Ok(None);
        }
        // Apart from the numbers that layers count up.
        self.last_lent = self.last_lent.wrapping_add(1) | 1 << 31;
        let mut bytes = request_bytes(LEND, self.last_lent, 0);
        bytes.extend(layout_words(layout).iter().flat_map(|w| w.to_le_bytes()));
        self.channel.send(&bytes, &[memory])?;
        self.lent.push(Lent { number: self.last_lent, at, there });
        Ok(Some(self.last_lent))
    }

    fn take_back(&mut self) -> Result<()> {
        while let Some(i) = self.lent.iter().position(|l| !l.there.is_there()) {
            let number = self.lent.swap_remove(i).number;
            self.detach(number)?;
        }
        Ok(())
    }

    pub fn keep_it(&mut self, window: usize, serial: u32, thing: Option<Keepsake>) {
        // Those without anything only matter as the end of earlier ones.
        if thing.is_some() || self.kept.contains_key(&(window as u32)) {
            self.kept.entry(window as u32).or_default().push_back((serial, thing));
        }
    }

    fn let_go(&mut self, event: Event) {
        match event {
            Event::Presented { window, serial } => {
                let Some(list) = self.kept.get_mut(&window) else { return };
                if let Some(i) = list.iter().position(|(s, _)| *s == serial) {
                    list.drain(..i);
                }
                if list.iter().all(|(_, t)| t.is_none()) {
                    self.kept.remove(&window);
                }
            }
            Event::Removed { window } => drop(self.kept.remove(&window)),
            _ => {}
        }
    }

    fn write_slot(&self, window: usize, record: Option<&Record>) {
        let at = HEADER + window * RECORD;
        let seq = self.records.load(at);
        self.records.store(at, seq.wrapping_add(1) | 1);
        match record.map(Record::pack) {
            Some(words) => words.iter().enumerate().skip(1).for_each(|(i, w)| self.records.store(at + i, *w)),
            // Unused.
            None => self.records.store(at + 1, 0),
        }
        self.records.store(at, (seq.wrapping_add(1) | 1).wrapping_add(1));
    }

    /// Change a window's record. The compositor looks at it after
    /// [`Client::commit`].
    pub fn write(&self, window: usize, record: &Record) {
        self.write_slot(window, Some(record));
    }

    /// Close a window. Leave its record alone until [`Event::Removed`].
    pub fn remove(&self, window: usize) -> Result<()> {
        self.write_slot(window, None);
        self.channel.send(&request_bytes(REMOVE, window as u32, 0), &[])
    }

    pub fn commit(&self, window: usize) -> Result<()> {
        self.channel.send(&request_bytes(COMMIT, window as u32, 0), &[])
    }

    pub fn start_move(&self, window: usize) -> Result<()> {
        self.channel.send(&request_bytes(MOVE, window as u32, 0), &[])
    }

    pub fn start_resize(&self, window: usize, edges: u32) -> Result<()> {
        self.channel.send(&request_bytes(RESIZE, window as u32, edges), &[])
    }

    pub fn set_state(&self, window: usize, state: u32) -> Result<()> {
        self.channel.send(&request_bytes(SET_STATE, window as u32, state), &[])
    }

    /// See [`Request::Activate`].
    pub fn activate(&self, window: usize) -> Result<()> {
        self.channel.send(&request_bytes(ACTIVATE, window as u32, 0), &[])
    }

    pub fn order(&self, window: usize, order: Order) -> Result<()> {
        self.channel.send(&request_bytes(ORDER, window as u32, order.pack()), &[])
    }

    /// Offer something in these formats, or stop if there are none. The source
    /// is any number but zero.
    pub fn offer(&self, kind: Kind, source: u32, formats: &[String]) -> Result<()> {
        let mut bytes = request_bytes(OFFER_THIS, kind as u32, source);
        let mut text = String::new();
        for f in formats.iter().filter(|f| !f.is_empty() && !f.contains('\n')) {
            if text.len() + f.len() < OFFER_BYTES {
                text += if text.is_empty() { "" } else { "\n" };
                text += f;
            }
        }
        bytes.extend(text.into_bytes());
        self.channel.send(&bytes, &[])
    }

    /// The formats of an offer. None if there is a newer one, and another event
    /// says so.
    pub fn formats(&self, kind: Kind, offer: u32) -> Option<Vec<String>> {
        let at = OFFERS_AT + kind as usize * OFFER;
        if offer == 0 || self.events.load(at) != offer {
            return None;
        }
        let length = (self.events.load(at + 1) as usize).min(OFFER_BYTES);
        let mut bytes: Vec<u8> =
            (0..length.div_ceil(4)).flat_map(|i| self.events.load(at + 2 + i).to_le_bytes()).collect();
        bytes.truncate(length);
        if self.events.load(at) != offer {
            return None;
        }
        String::from_utf8(bytes).ok().map(|t| t.lines().map(Into::into).collect())
    }

    /// Have what is offered sent to a pipe. If that isn't possible, it closes.
    pub fn paste(&self, offer: u32, format: &str, to: &Handle) -> Result<()> {
        let mut bytes = request_bytes(PASTE, offer, 0);
        bytes.extend(format.as_bytes().iter().take(OFFER_BYTES));
        self.channel.send(&bytes, &[to])
    }

    pub fn accept(&self, offer: u32, action: u32) -> Result<()> {
        self.channel.send(&request_bytes(ACCEPT, offer, action), &[])
    }

    pub fn finish(&self, offer: u32, action: u32) -> Result<()> {
        self.channel.send(&request_bytes(FINISH, offer, action), &[])
    }

    /// Change what the pointer looks like while it is on this layer's windows.
    /// It is an arrow again whenever it comes to another window.
    pub fn pointer(&self, shape: Shape) -> Result<()> {
        self.channel.send(&request_bytes(POINTER, shape as u32, 0), &[])
    }

    /// Use the first pixels of a buffer, with transparency. They are copied. No
    /// side may be more than [`MAX_CURSOR`].
    pub fn pointer_image(&self, buffer: u32, size: (u32, u32), hot: (u32, u32)) -> Result<()> {
        let arg = u32::from_le_bytes([size.0, size.1, hot.0, hot.1].map(|v| v.min(MAX_CURSOR) as u8));
        self.channel.send(&request_bytes(POINTER_IMAGE, buffer, arg), &[])
    }

    /// See the interface.
    pub fn icon(&self, window: usize, size: (u32, u32), pixels: &[u32]) -> Result<bool> {
        if self.events.load(KNOWS_AT) < KNOWS_ICONS {
            return Ok(false);
        }
        let (side, pixels) = square(size, pixels, MAX_ICON);
        if side == 0 {
            return self.channel.send(&request_bytes(ICON, window as u32, 0), &[]).map(|()| true);
        }
        let memory = SharedMemory::create(pixels.len() * 4)?;
        memory.copy_in(0, &pixels);
        self.channel.send(&request_bytes(ICON, window as u32, side), &[&memory.handle()?]).map(|()| true)
    }

    /// See the interface.
    pub fn watch_clipboard(&self) -> Result<bool> {
        self.ask_newer(KNOWS_CLIPBOARD_TOOLS, [WATCH_CLIPBOARD, 0, 0], &[])
    }

    /// Say something that only newer compositors know. False if this isn't one.
    fn ask_newer(&self, knows: u32, [kind, id, arg]: [u32; 3], more: &[u32]) -> Result<bool> {
        if self.events.load(KNOWS_AT) < knows {
            return Ok(false);
        }
        let mut bytes = request_bytes(kind, id, arg);
        bytes.extend(more.iter().flat_map(|w| w.to_le_bytes()));
        self.channel.send(&bytes, &[]).map(|()| true)
    }

    /// See the interface.
    pub fn watch_motion(&self, on: bool) -> Result<bool> {
        self.ask_newer(KNOWS_HOLDING, [WATCH_MOTION, 0, on as u32], &[])
    }

    /// See the interface.
    pub fn hold(&self, window: usize, hold: Option<Hold>, a: Area) -> Result<bool> {
        let how = hold.map_or(0, |h| h as u32 + 1);
        self.ask_newer(KNOWS_HOLDING, [HOLD, window as u32, how], &[a.x, a.y, a.w, a.h])
    }

    /// See the interface.
    pub fn shift_pointer(&self, window: usize, x: i32, y: i32) -> Result<bool> {
        self.ask_newer(KNOWS_HOLDING, [SHIFT_POINTER, window as u32, x as u32], &[y as u32])
    }

    /// See the interface.
    pub fn stay_awake(&self, window: usize, on: bool) -> Result<bool> {
        self.ask_newer(KNOWS_USE, [STAY_AWAKE, window as u32, on as u32], &[])
    }

    /// See the interface.
    pub fn watch_use(&self, on: bool) -> Result<bool> {
        self.ask_newer(KNOWS_USE, [WATCH_USE, 0, on as u32], &[])
    }

    /// See the interface.
    pub fn take_keys(&self, window: usize, on: bool) -> Result<bool> {
        self.ask_newer(KNOWS_KEYS, [TAKE_KEYS, window as u32, on as u32], &[])
    }

    /// Somebody who wants what this layer has offered. Look after each round of
    /// events.
    pub fn next_paste(&mut self) -> Option<Paste> {
        self.pastes.pop_front()
    }

    /// The next event. Call until None before waiting on [`Client::source`].
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        loop {
            match self.channel.recv()? {
                Received::Message(bytes, mut handles) => {
                    let head = bytes.split_at_checked(12).map(|(h, t)| (words(h), t));
                    let Some((head, format)) = head.filter(|_| handles.len() == 1) else { continue };
                    if let [EVENTS_HERE, ..] = head[..] {
                        self.events = open_events(handles.remove(0))?;
                        continue;
                    }
                    if let ([PASTE, kind, source], Ok(format)) = (&head[..], String::from_utf8(format.into())) {
                        let Some(kind) = Kind::new(*kind) else { continue };
                        self.pastes.push_back(Paste { kind, source: *source, format, to: handles.remove(0) });
                    }
                }
                Received::Empty => break,
                Received::Closed => return Err(Error::new(ErrorKind::BrokenPipe, "compositor closed the connection")),
            }
        }
        while self.tail != self.events.load(2) {
            let at = HEADER + (self.tail % EVENTS) as usize * EVENT;
            let event = Event::unpack(std::array::from_fn(|i| self.events.load(at + i)));
            self.tail = self.tail.wrapping_add(1);
            self.records.store(2, self.tail);
            // Skip kinds added by a newer compositor.
            if let Some(event) = event {
                self.let_go(event);
                return Ok(Some(event));
            }
        }
        self.take_back()?;
        Ok(None)
    }
}

/// A picture in the middle of a square with at most this side. Each pixel is the average of what it covers.
fn square((w, h): (u32, u32), pixels: &[u32], most: u32) -> (u32, Vec<u32>) {
    let all = w.max(h);
    if w == 0 || h == 0 || pixels.len() as u64 != w as u64 * h as u64 {
        return (0, vec![]);
    }
    let side = all.min(most);
    if (w, h) == (side, side) {
        return (side, pixels.to_vec());
    }
    // In parts of a pixel, so that all borders are whole numbers.
    let (all, side, w, h) = (all as u64, side as u64, w as u64, h as u64);
    let (left, top) = ((all - w) / 2, (all - h) / 2);
    // Which pixels of one side go into one of the new ones, and how much of each.
    let parts = |to: u64, before: u64, there: u64| {
        let (from, until) = (to * all, (to + 1) * all);
        (from / side..until.div_ceil(side)).filter(move |i| (before..before + there).contains(i)).map(move |i| {
            let part = until.min((i + 1) * side) - from.max(i * side);
            ((i - before) as usize, part)
        })
    };
    let columns: Vec<Vec<(usize, u64)>> = (0..side).map(|x| parts(x, left, w).collect()).collect();
    let mut new = Vec::with_capacity((side * side) as usize);
    for y in 0..side {
        let rows: Vec<(usize, u64)> = parts(y, top, h).collect();
        for column in &columns {
            let mut sums = [0u64; 4];
            for (y, high) in &rows {
                for (x, wide) in column {
                    let bytes = pixels[y * w as usize + x].to_le_bytes();
                    sums.iter_mut().zip(bytes).for_each(|(s, b)| *s += b as u64 * high * wide);
                }
            }
            new.push(u32::from_le_bytes(sums.map(|s| ((s + all * all / 2) / (all * all)) as u8)));
        }
    }
    (side as u32, new)
}

#[cfg(test)]
mod tests {
    use super::square;

    #[test]
    fn icons_become_squares() {
        let (a, b) = (0xff10_2030, 0xff30_4050);
        assert_eq!(square((2, 2), &[a, b, b, a], 4), (2, vec![a, b, b, a]));
        // Four become one.
        assert_eq!(square((4, 4), &[a, b].repeat(8), 2), (2, vec![0xff20_3040; 4]));
        // Above and below it is nothing.
        assert_eq!(square((3, 1), &[a; 3], 4), (3, [[0; 3], [a; 3], [0; 3]].concat()));
        // Not a whole number of pixels, and nothing gets darker.
        assert_eq!(square((100, 100), &[a; 10_000], 64), (64, vec![a; 4096]));
        for bad in [square((0, 4), &[], 64), square((2, 2), &[a; 3], 64), square((!0, !0), &[a], 64)] {
            assert_eq!(bad, (0, vec![]));
        }
    }
}
