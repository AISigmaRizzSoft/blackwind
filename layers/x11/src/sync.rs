// SPDX-License-Identifier: MIT
//! SYNC: signals and counters that apps share with us and with each other.
//! Graphics drivers use the signals to know when a picture isn't needed any more.
use crate::fake::Fake;
use crate::server::*;
use bw_abi::keep;
use bwos::gpu::SharedFence;
use std::time::{Duration, Instant};
use x11rb_protocol::protocol::sync::*;
use x11rb_protocol::protocol::Request as R;

const BAD_COUNTER: u8 = SYNC.error;
const BAD_ALARM: u8 = SYNC.error + 1;
const BAD_FENCE: u8 = SYNC.error + 2;
/// The only counter of ours: the time in milliseconds. For how long the user has
/// been away, there is the other extension.
const TIME: u32 = 0x120;
/// Nobody tells us when an app gives a shared signal, so look this often. Most
/// of them wait by themselves.
const LOOK_AGAIN: Duration = Duration::from_millis(2);

pub enum Fence {
    Own(bool),
    Shared(SharedFence),
}

keep!(
    enum Fence {
        Own(given),
        Shared(fence),
    }
);

impl Fence {
    pub fn is_given(&self) -> bool {
        match self {
            Fence::Own(given) => *given,
            Fence::Shared(f) => f.is_given(),
        }
    }

    pub fn give(&mut self) {
        match self {
            Fence::Own(given) => *given = true,
            Fence::Shared(f) => f.give(),
        }
    }
}

/// When a counter gets to some value.
#[derive(Clone, Copy)]
pub struct Test {
    counter: u32,
    kind: TESTTYPE,
    value: i64,
}

keep!(struct Test { counter, kind as u32, value });

impl Test {
    /// Some kinds look at the way that it got there.
    fn passes(&self, old: i64, new: i64) -> bool {
        match self.kind {
            TESTTYPE::POSITIVE_TRANSITION => old < self.value && new >= self.value,
            TESTTYPE::NEGATIVE_TRANSITION => old > self.value && new <= self.value,
            TESTTYPE::POSITIVE_COMPARISON => new >= self.value,
            _ => new <= self.value,
        }
    }

    fn is_transition(&self) -> bool {
        [TESTTYPE::POSITIVE_TRANSITION, TESTTYPE::NEGATIVE_TRANSITION].contains(&self.kind)
    }
}

pub struct Alarm {
    test: Test,
    relative: bool,
    delta: i64,
    events: bool,
    active: bool,
}

keep!(struct Alarm { test, relative, delta, events, active });

/// What an app waits for before its next request is handled.
pub enum Condition {
    /// Each with how far the counter must be past it to send an event.
    Counters(Vec<(Test, i64)>),
    Fences(Vec<u32>),
    /// Until some time, to do this then.
    Fake(u32, Fake),
}

keep!(
    enum Condition {
        Counters(tests),
        Fences(fences),
        Fake(until, fake),
    }
);

fn number(v: Int64) -> i64 {
    (v.hi as i64) << 32 | v.lo as i64
}

fn split(v: i64) -> Int64 {
    Int64 { hi: (v >> 32) as i32, lo: v as u32 }
}

impl Server {
    pub fn sync_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::SyncInitialize(_) => {
                self.reply(c, InitializeReply { sequence: 0, length: 0, major_version: 3, minor_version: 1 });
            }
            R::SyncListSystemCounters(_) => {
                let time = Systemcounter { counter: TIME, resolution: split(1), name: b"SERVERTIME".to_vec() };
                self.reply(c, ListSystemCountersReply { sequence: 0, length: 0, counters: vec![time] });
            }
            R::SyncCreateCounter(r) => self.insert(c, r.id, Thing::Counter(number(r.initial_value)))?,
            R::SyncSetCounter(r) => {
                self.own_counter(c, r.counter)?;
                self.set_counter(r.counter, number(r.value));
            }
            R::SyncChangeCounter(r) => {
                let old = self.own_counter(c, r.counter)?;
                let new = old.checked_add(number(r.amount)).ok_or(Fail(BAD_VALUE, r.amount.hi as u32))?;
                self.set_counter(r.counter, new);
            }
            R::SyncQueryCounter(r) => {
                let counter_value = split(self.counter(r.counter)?);
                self.reply(c, QueryCounterReply { sequence: 0, length: 0, counter_value });
            }
            R::SyncDestroyCounter(r) => {
                self.own_counter(c, r.counter)?;
                self.things.remove(&r.counter);
                for t in self.things.values_mut() {
                    if let Thing::Alarm(a) = t {
                        a.active &= a.test.counter != r.counter;
                    }
                }
            }
            R::SyncAwait(r) => {
                if r.wait_list.is_empty() {
                    return Err(Fail(BAD_VALUE, 0));
                }
                let one = |w: &Waitcondition| {
                    let t = &w.trigger;
                    let test = self.test(t.counter, t.wait_type, number(t.wait_value), t.test_type)?;
                    Ok((test, number(w.event_threshold)))
                };
                let all = r.wait_list.iter().map(one).collect::<Res<Vec<_>>>()?;
                // What is true from the start counts, also for transitions.
                let waits = !all.iter().any(|(t, _)| {
                    let now = self.counter(t.counter).unwrap_or(0);
                    let before = if t.kind == TESTTYPE::POSITIVE_TRANSITION { i64::MIN } else { i64::MAX };
                    t.passes(before, now)
                });
                if waits {
                    self.clients.get_mut(&c).unwrap().waits_for = Some(Condition::Counters(all));
                } else {
                    self.tell_counters(c, &all);
                }
            }
            R::SyncCreateAlarm(r) => {
                let a = &r.value_list;
                let kind = a.test_type.unwrap_or(TESTTYPE::POSITIVE_COMPARISON);
                let mut new = Alarm {
                    test: Test { counter: 0, kind, value: 0 },
                    relative: false,
                    delta: 1,
                    events: true,
                    active: true,
                };
                self.check_new(c, r.id)?;
                self.change_alarm(&mut new, a)?;
                self.things.insert(r.id, Thing::Alarm(Box::new(new)));
                self.check_alarms(None);
            }
            R::SyncChangeAlarm(r) => {
                let a = &r.value_list;
                let Some(Thing::Alarm(old)) = self.things.get(&r.id).filter(|_| Self::owner(r.id) == c) else {
                    return Err(Fail(BAD_ALARM, r.id));
                };
                let mut new = Alarm { active: true, ..**old };
                let a = CreateAlarmAux {
                    counter: a.counter,
                    value_type: a.value_type,
                    value: a.value,
                    test_type: a.test_type,
                    delta: a.delta,
                    events: a.events,
                };
                self.change_alarm(&mut new, &a)?;
                self.things.insert(r.id, Thing::Alarm(Box::new(new)));
                self.check_alarms(None);
            }
            R::SyncQueryAlarm(r) => {
                let Some(Thing::Alarm(a)) = self.things.get(&r.alarm) else { return Err(Fail(BAD_ALARM, r.alarm)) };
                let wait_type = if a.relative { VALUETYPE::RELATIVE } else { VALUETYPE::ABSOLUTE };
                let Test { counter, kind, value } = a.test;
                let r = QueryAlarmReply {
                    sequence: 0,
                    length: 0,
                    trigger: Trigger { counter, wait_type, wait_value: split(value), test_type: kind },
                    delta: split(a.delta),
                    events: a.events,
                    state: if a.active { ALARMSTATE::ACTIVE } else { ALARMSTATE::INACTIVE },
                };
                self.reply(c, r);
            }
            R::SyncDestroyAlarm(r) => {
                let mine = Self::owner(r.alarm) == c;
                let Some(Thing::Alarm(a)) = self.things.get(&r.alarm).filter(|_| mine) else {
                    return Err(Fail(BAD_ALARM, r.alarm));
                };
                let (events, test) = (a.events, a.test);
                self.things.remove(&r.alarm);
                if events {
                    let value = self.counter(test.counter).unwrap_or(0);
                    self.tell_alarm(r.alarm, value, test.value, ALARMSTATE::DESTROYED);
                }
            }
            // All are equal here.
            R::SyncSetPriority(_) => {}
            R::SyncGetPriority(_) => self.reply(c, GetPriorityReply { sequence: 0, length: 0, priority: 0 }),

            R::SyncCreateFence(r) => {
                self.drawable_depth(r.drawable)?;
                self.insert(c, r.fence, Thing::Fence(Fence::Own(r.initially_triggered)))?;
            }
            R::SyncTriggerFence(r) => self.fence(c, r.fence)?.give(),
            R::SyncResetFence(r) => {
                let f = self.fence(c, r.fence)?;
                if !f.is_given() {
                    return Err(Fail(BAD_MATCH, r.fence));
                }
                match f {
                    Fence::Own(given) => *given = false,
                    Fence::Shared(f) => f.reset(),
                }
            }
            R::SyncDestroyFence(r) => {
                self.fence(c, r.fence)?;
                self.things.remove(&r.fence);
            }
            R::SyncQueryFence(r) => {
                let triggered = self.fence(c, r.fence)?.is_given();
                self.reply(c, QueryFenceReply { sequence: 0, length: 0, triggered });
            }
            R::SyncAwaitFence(r) => {
                if r.fence_list.is_empty() {
                    return Err(Fail(BAD_VALUE, 0));
                }
                for f in &*r.fence_list {
                    self.fence(c, *f)?;
                }
                self.clients.get_mut(&c).unwrap().waits_for = Some(Condition::Fences(r.fence_list.into_owned()));
                self.wake_up();
            }
            r => return self.gpu_request(c, r),
        }
        Ok(())
    }

    /// Signals work between processes of one app.
    pub fn fence(&mut self, c: u32, id: u32) -> Res<&mut Fence> {
        let mine = self.same_app(c, Self::owner(id));
        match self.things.get_mut(&id) {
            Some(Thing::Fence(f)) if mine => Ok(f),
            _ => Err(Fail(BAD_FENCE, id)),
        }
    }

    fn counter(&self, id: u32) -> Res<i64> {
        match self.things.get(&id) {
            Some(Thing::Counter(v)) => Ok(*v),
            _ if id == TIME => Ok(self.time() as i64),
            _ => Err(Fail(BAD_COUNTER, id)),
        }
    }

    fn own_counter(&self, c: u32, id: u32) -> Res<i64> {
        let value = self.counter(id)?;
        if self.same_app(c, Self::owner(id)) {
            Ok(value)
        } else {
            Err(Fail(BAD_ACCESS, id))
        }
    }

    fn test(&self, counter: u32, by: VALUETYPE, value: i64, kind: TESTTYPE) -> Res<Test> {
        let now = self.counter(counter)?;
        let value = match u32::from(by) {
            0 => value,
            1 => now.checked_add(value).ok_or(Fail(BAD_VALUE, value as u32))?,
            n => return Err(Fail(BAD_VALUE, n)),
        };
        if u32::from(kind) > 3 {
            return Err(Fail(BAD_VALUE, kind.into()));
        }
        Ok(Test { counter, kind, value })
    }

    fn change_alarm(&self, to: &mut Alarm, a: &CreateAlarmAux) -> Res {
        let counter = a.counter.unwrap_or(to.test.counter);
        to.relative = a.value_type.map_or(to.relative, |t| t == VALUETYPE::RELATIVE);
        to.delta = a.delta.map_or(to.delta, number);
        to.events = a.events.map_or(to.events, |e| e != 0);
        let kind = a.test_type.unwrap_or(to.test.kind);
        let by = a.value_type.filter(|_| a.value.is_some()).unwrap_or(VALUETYPE::ABSOLUTE);
        to.test = if counter == 0 {
            Test { counter, kind, value: a.value.map_or(to.test.value, number) }
        } else {
            self.test(counter, by, a.value.map_or(to.test.value, number), kind)?
        };
        // A step the wrong way would never get past the value.
        let up = [TESTTYPE::POSITIVE_COMPARISON, TESTTYPE::POSITIVE_TRANSITION].contains(&kind);
        if up && to.delta < 0 || !up && to.delta > 0 {
            return Err(Fail(BAD_MATCH, 0));
        }
        to.active = counter != 0;
        Ok(())
    }

    fn set_counter(&mut self, id: u32, new: i64) {
        let Some(Thing::Counter(v)) = self.things.get_mut(&id) else { return };
        let old = std::mem::replace(v, new);
        self.check_alarms(Some((id, old)));
        let passes = |w: &Condition| match w {
            Condition::Counters(all) => all.iter().any(|(t, _)| t.counter == id && t.passes(old, new)),
            _ => false,
        };
        let done = |c: &crate::client::Client| c.waits_for.as_ref().is_some_and(passes);
        let ids: Vec<u32> = self.clients.iter().filter(|(_, c)| done(c)).map(|(id, _)| *id).collect();
        for c in ids {
            self.end_wait(c);
        }
    }

    fn end_wait(&mut self, c: u32) {
        match self.clients.get_mut(&c).and_then(|c| c.waits_for.take()) {
            Some(Condition::Counters(all)) => self.tell_counters(c, &all),
            Some(Condition::Fake(_, fake)) => self.do_fake(c, fake),
            _ => {}
        }
    }

    /// Say how far the counters of a wait are.
    fn tell_counters(&mut self, c: u32, all: &[(Test, i64)]) {
        let far = |s: &Server, (t, threshold): &(Test, i64)| {
            let Ok(now) = s.counter(t.counter) else { return true };
            let up = [TESTTYPE::POSITIVE_COMPARISON, TESTTYPE::POSITIVE_TRANSITION].contains(&t.kind);
            let past = now.saturating_sub(t.value);
            if up {
                past >= *threshold
            } else {
                past <= *threshold
            }
        };
        let list: Vec<Test> = all.iter().filter(|t| far(self, t)).map(|t| t.0).collect();
        for (i, t) in list.iter().enumerate() {
            let now = self.counter(t.counter);
            let e = CounterNotifyEvent {
                response_type: SYNC.event,
                kind: 0,
                sequence: 0,
                counter: t.counter,
                wait_value: split(t.value),
                counter_value: split(now.as_ref().map_or(0, |v| *v)),
                timestamp: self.time(),
                count: (list.len() - 1 - i) as u16,
                destroyed: now.is_err(),
            };
            self.event(c, e);
        }
    }

    fn tell_alarm(&mut self, alarm: u32, counter: i64, value: i64, state: ALARMSTATE) {
        let e = AlarmNotifyEvent {
            response_type: SYNC.event + 1,
            kind: 1,
            sequence: 0,
            alarm,
            counter_value: split(counter),
            alarm_value: split(value),
            timestamp: self.time(),
            state,
        };
        self.event(Self::owner(alarm), e);
    }

    /// See which alarms are due, after a counter had this value before.
    fn check_alarms(&mut self, changed: Option<(u32, i64)>) {
        let mut due = vec![];
        for (id, t) in &self.things {
            let Thing::Alarm(a) = t else { continue };
            let Ok(now) = self.counter(a.test.counter) else { continue };
            let old = match changed {
                Some((c, old)) if c == a.test.counter => old,
                Some(_) => continue,
                // Time only goes forward, and an alarm moves on when it was due.
                None if a.test.counter == TIME => i64::MIN,
                None => now,
            };
            if a.active && a.test.passes(old, now) {
                due.push((*id, now));
            }
        }
        for (id, now) in due {
            let Some(Thing::Alarm(a)) = self.things.get_mut(&id) else { continue };
            let (was, delta) = (a.test.value, a.delta);
            if delta == 0 {
                a.active = a.test.is_transition() && a.test.counter != TIME;
            } else {
                // The first step past the counter.
                let steps = (now.abs_diff(was) / delta.unsigned_abs()).saturating_add(1);
                let step = i64::try_from(steps).ok().and_then(|n| n.checked_mul(delta));
                match step.and_then(|s| was.checked_add(s)) {
                    Some(next) => a.test.value = next,
                    None => a.active = false,
                }
            }
            let state = if a.active { ALARMSTATE::ACTIVE } else { ALARMSTATE::INACTIVE };
            if a.events {
                self.tell_alarm(id, now, was, state);
            }
        }
    }

    /// Look at everything that changes without a request.
    pub fn wake_up(&mut self) {
        let mut done = vec![];
        for (id, c) in &self.clients {
            let ends = match &c.waits_for {
                None => false,
                Some(Condition::Counters(all)) => all.iter().any(|(t, _)| match self.counter(t.counter) {
                    Ok(now) => t.counter == TIME && t.passes(i64::MIN, now),
                    // It was destroyed.
                    Err(_) => true,
                }),
                Some(Condition::Fences(all)) => all.iter().any(|f| match self.things.get(f) {
                    Some(Thing::Fence(f)) => f.is_given(),
                    _ => true,
                }),
                Some(Condition::Fake(until, _)) => self.time() >= *until,
            };
            if ends {
                done.push(*id);
            }
        }
        done.into_iter().for_each(|c| self.end_wait(c));
        if self.next_alarm().is_some() {
            self.check_alarms(None);
        }
    }

    fn next_alarm(&self) -> Option<i64> {
        let times = self.things.values().filter_map(|t| match t {
            Thing::Alarm(a) if a.active && a.test.counter == TIME => Some(a.test.value),
            _ => None,
        });
        times.min()
    }

    /// When to do that at the latest.
    pub fn wake_up_at(&self) -> Option<Instant> {
        let mut next = self.next_alarm();
        for c in self.clients.values() {
            match &c.waits_for {
                Some(Condition::Fences(_)) => return Some(Instant::now() + LOOK_AGAIN),
                Some(Condition::Counters(all)) => {
                    let times = all.iter().filter(|t| t.0.counter == TIME).map(|t| t.0.value);
                    next = next.into_iter().chain(times).min();
                }
                Some(Condition::Fake(until, _)) => next = next.into_iter().chain([*until as i64]).min(),
                None => {}
            }
        }
        let left = next?.saturating_sub(self.time() as i64).clamp(1, 1 << 30);
        Some(Instant::now() + Duration::from_millis(left as u64))
    }
}
