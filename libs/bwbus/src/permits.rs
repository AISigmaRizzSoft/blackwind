// SPDX-License-Identifier: MIT
//! For programs that hold something back from apps until the user allows it.
//!
//! systemb knows the user's rules. If they say to ask, the shell asks, and the answer comes later.
use crate::{map, Bus, Call, Value, SYSTEMB};
use bw_abi::keep;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};

const SHELL: &str = "shell";
/// Apps that are gone may be among as many.
const MOST: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum May {
    Yes,
    No,
    /// The user is being asked. Ask again when [`Permits::told`] says so.
    Wait,
}

/// What is known about one app and one permission.
#[derive(Default)]
struct Known {
    /// The user's answer to a question, as long as the rules say to ask.
    once: Option<bool>,
    /// What the rules say, if they do.
    rule: Option<bool>,
    /// The number of the question that is open.
    asked: Option<i64>,
    /// The rules may be others by now.
    is_old: bool,
    /// Whoever asked the user is gone, so the answer is no for this time.
    is_lost: bool,
}
keep!(struct Known { once, rule, asked, is_old, is_lost });

#[derive(Default)]
pub struct Permits {
    known: BTreeMap<(u32, String), Known>,
    last: i64,
    /// systemb tells us about changes.
    listens: bool,
}
keep!(struct Permits { known, last, listens });

/// A refusal is an answer, too.
fn soft(result: Result<(Value, Vec<bwos::Handle>)>) -> Result<Option<Value>> {
    match result {
        Ok((v, _)) => Ok(Some(v)),
        Err(e) if e.kind() == ErrorKind::Other => Ok(None),
        Err(e) => Err(e),
    }
}

impl Permits {
    /// Whether an app may do something. `app` is the caller's number for it, for which an answer of the user holds, and
    /// `process` one of its processes.
    pub fn may(&mut self, bus: &mut Bus, app: u32, process: u32, what: &str) -> Result<May> {
        Ok(self.decide(bus, app, process, what, true)?.unwrap_or(May::Wait))
    }

    /// The same without asking the user. None if that is needed, or going on.
    pub fn is_decided(&mut self, bus: &mut Bus, app: u32, process: u32, what: &str) -> Result<Option<bool>> {
        let may = self.decide(bus, app, process, what, false)?;
        Ok(may.filter(|m| *m != May::Wait).map(|m| m == May::Yes))
    }

    /// None if the user would have to be asked, but shouldn't be.
    fn decide(&mut self, bus: &mut Bus, app: u32, process: u32, what: &str, asks: bool) -> Result<Option<May>> {
        if !self.listens {
            self.listens = soft(bus.call(SYSTEMB, "tell-permissions", map([]), &[]))?.is_some();
        }
        if self.known.len() >= MOST {
            self.known.retain(|_, k| k.asked.is_some());
        }
        let k = self.known.entry((app, what.into())).or_default();
        if k.asked.is_some() {
            return Ok(Some(May::Wait));
        }
        if asks && std::mem::take(&mut k.is_lost) {
            return Ok(Some(May::No));
        }
        if k.is_old || k.once.or(k.rule).is_none() {
            let about = || map([("process", i64::from(process).into()), ("what", what.into())]);
            let Some(answer) = soft(bus.call(SYSTEMB, "may", about(), &[]))? else {
                // It doesn't know this, so nobody can have allowed it.
                return Ok(Some(May::No));
            };
            k.is_old = false;
            k.rule = match answer.get("answer").and_then(Value::str) {
                Some("allow") => Some(true),
                Some("ask") => None,
                _ => Some(false),
            };
            if k.rule.is_some() {
                k.once = None;
            } else if k.once.is_none() && !asks {
                return Ok(None);
            } else if k.once.is_none() {
                self.last += 1;
                let id = self.last;
                let watch = map([("program", SHELL.into())]);
                let mut body = about();
                if let Value::Map(b) = &mut body {
                    b.insert("id".into(), id.into());
                }
                let is_there = soft(bus.call(SYSTEMB, "tell-when-gone", watch, &[]))?.is_some();
                if !is_there {
                    // Nobody can be asked now. The next time may be different.
                    return Ok(Some(May::No));
                }
                // All apps would have to wait with us for an answer.
                bus.post(SHELL, "ask-permission", body)?;
                k.asked = Some(id);
                return Ok(Some(May::Wait));
            }
        }
        Ok(Some(if k.rule.or(k.once) == Some(true) { May::Yes } else { May::No }))
    }

    /// An app is gone, and its number will be for another.
    pub fn forget(&mut self, app: u32) {
        self.known.retain(|(a, _), _| *a != app);
    }

    /// Something was called. True if it was about this, and [`Permits::may`] may say something else now.
    pub fn told(&mut self, call: &Call) -> bool {
        let text = |k| call.body.get(k).and_then(Value::str);
        match (&*call.from, &*call.member) {
            (SHELL, "permission-answer") => {
                let id = call.body.get("id").and_then(Value::int);
                let allow = call.body.get("allow").and_then(Value::bool) == Some(true);
                let open = self.known.values_mut().find(|k| id.is_some() && k.asked == id);
                open.map(|k| (k.asked, k.once) = (None, Some(allow))).is_some()
            }
            (SYSTEMB, "permissions-changed") => {
                self.known.values_mut().for_each(|k| k.is_old = true);
                true
            }
            // Nobody will answer. Asking again at once could make it crash again.
            (SYSTEMB, "gone") if text("program") == Some(SHELL) => {
                self.known.values_mut().for_each(|k| k.is_lost |= k.asked.take().is_some());
                true
            }
            _ => false,
        }
    }
}
