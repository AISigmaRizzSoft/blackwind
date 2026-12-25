// SPDX-License-Identifier: MIT
//! `bw-test-monitors NAME=WIDTHxHEIGHT...`: these monitors, which nobody sees, for sessions that test how they are
//! arranged. Answers calls like `bw-screen` does, but keeps nothing.
#[path = "../../../screen/src/arrange.rs"]
#[allow(dead_code)]
mod arrange;

use arrange::{Arrangement, Real};
use bwbus::{map, until_session_ends, Bus};
use bwos::{wait, Channel, Received, Wait};
use bwwm::monitors::id_of;
use bwwm::output::{encode, Input};
use std::io::{Error, Result};

fn place(channel: &Channel, arrangement: &Arrangement, all: &[Real]) -> Result<()> {
    let off = arrangement.off();
    let on: Vec<Real> = all.iter().filter(|m| !off.iter().any(|o| o == m.0)).copied().collect();
    let on = if on.is_empty() { all.to_vec() } else { on };
    let places = arrangement.place(&on);
    for (number, (i, area)) in places.iter().enumerate() {
        let (number, count) = (number as u32, places.len() as u32);
        channel.send(&encode(&Input::Monitor { id: id_of(on[*i].0), number, count, area: *area }), &[])?;
    }
    Ok(())
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let read = |a: &'_ String| -> Option<(String, (u32, u32))> {
        let (name, size) = a.split_once('=')?;
        let (w, h) = size.split_once('x')?;
        Some((name.into(), (w.parse().ok()?, h.parse().ok()?)))
    };
    let all: Option<Vec<_>> = args.iter().map(read).collect();
    let all = all.ok_or_else(|| Error::other("usage: bw-test-monitors NAME=WIDTHxHEIGHT..."))?;
    let all: Vec<Real> = all.iter().map(|(n, s)| (n.as_str(), *s)).collect();

    let mut bus = Bus::connect()?;
    let (_, handles) = bus.call("compositor", "connect-screen", map([]), &[])?;
    let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no channel"))?;
    let channel = Channel::from_handle(handle);
    let mut arrangement = Arrangement::default();
    place(&channel, &arrangement, &all)?;
    bus.ready()?;
    loop {
        while let Some(call) = bus.next_call()? {
            let result = match call.member.as_str() {
                "monitors" => Ok(()),
                "arrange" => arrangement.change(&call.body).map(|new| arrangement = new),
                m => Err(format!("no method {m}")),
            };
            place(&channel, &arrangement, &all)?;
            bus.reply(&call, result.map(|()| (arrangement.list(&all), vec![])))?;
        }
        // Nothing that the compositor has to say matters.
        loop {
            match channel.recv()? {
                Received::Message(..) => {}
                Received::Empty => break,
                Received::Closed => return Err(Error::other("the compositor is gone")),
            }
        }
        wait(&[Wait::read(bus.source()), Wait::read(&channel)], None)?;
    }
}

fn main() {
    if let Err(e) = until_session_ends(run()) {
        eprintln!("test-monitors: {e}");
        std::process::exit(1);
    }
}
