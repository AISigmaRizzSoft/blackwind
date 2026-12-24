// SPDX-License-Identifier: MIT
//! Misbehaves on purpose. Exits with 0 if everything it tried was contained.
//!
//!     bw-rogue ungranted | records | malformed | crash
use bwbus::{map, Bus, Value};
use bwos::{Access, Channel, Received, SharedMemory};
use std::io::ErrorKind;

type Res = Result<(), Box<dyn std::error::Error>>;

/// Ask for things the session file didn't allow.
fn ungranted(bus: &mut Bus) -> Res {
    for (to, member) in [
        ("compositor", "connect-layer"),
        ("compositor", "screenshot"),
        ("compositor", "windows"),
        ("compositor", "key"),
        ("compositor", "thumbnail"),
        ("compositor", "control"),
        ("systemb", "programs"),
        ("systemb", "apps"),
        ("systemb", "start-app"),
        ("systemb", "offer-apps"),
        ("systemb", "end-session"),
    ] {
        match bus.call(to, member, map([]), &[]) {
            Err(e) if e.to_string().contains("grant") => {}
            Err(e) => return Err(format!("{to} {member}: unexpected refusal: {e}").into()),
            Ok(_) => return Err(format!("{to} {member} was allowed").into()),
        }
    }
    // Fits when sent, but not once systemb adds who sent it.
    let size = (bwos::MAX_MESSAGE - 200..bwos::MAX_MESSAGE).rev();
    for n in size {
        match bus.call("compositor", "windows", Value::Str("x".repeat(n)), &[]) {
            Err(e) if e.kind() == ErrorKind::InvalidInput => continue,
            Err(e) if e.to_string() == "message too large" => return Ok(()),
            r => return Err(format!("oversized message: {:?}", r.map(|_| ())).into()),
        }
    }
    Err("never found a message on the edge".into())
}

/// Connect properly, then fill the shared memory with noise, many times over.
fn records(bus: &mut Bus) -> Res {
    let mut seed = 0x2545f4914f6cdd1du64;
    let mut random = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as u32 % n
    };
    let mut dropped = 0;
    for round in 0..220 {
        let (_, mut h) = bus.call("compositor", "connect-layer", map([]), &[])?;
        let channel = Channel::from_handle(h.remove(2));
        if SharedMemory::open(h.remove(1), Access::ReadWrite).is_ok() {
            return Err("could write to the event ring".into());
        }
        let memory = SharedMemory::open(h.remove(0), Access::ReadWrite)?;
        let pixels = SharedMemory::create(64 * 64 * 4)?;
        let bytes = |kind: u32, id: u32| [kind, id, 0].map(u32::to_le_bytes).concat();
        channel.send(&bytes(2, 1), &[&pixels.handle()?])?;
        for _ in 0..50 {
            for _ in 0..random(40) {
                // Small numbers too, so that some records look valid.
                let value = [random(4), random(70), u32::MAX, random(u32::MAX)][random(4) as usize];
                memory.store(random(memory.words() as u32) as usize, value);
            }
            if channel.send(&bytes(random(8), random(4)), &[]).is_err() {
                break;
            }
            // Wait for the answer now and then; otherwise just race.
            if random(4) == 0 {
                std::thread::yield_now();
            }
        }
        // Then clear the noise and present one record with a single fault, so
        // that nothing else can be the reason for being dropped.
        for w in 3..memory.words() {
            memory.store(w, 0);
        }
        // A 64x64 window on a 64x64 buffer, then one word changed.
        let good = [2, 1, 64, 64, 1, 1, 0, 0, 0, 0, 0, 0, 64, 64, 0, 0, 64, 64];
        // The first of these is a shell window, for which the grant is missing.
        let faults = [
            (1, 1 | 8),
            (2, 70),
            (3, 65),
            (2, 0),
            (3, 0),
            (2, 65536),
            (3, 8193),
            (4, 2),
            (10, 1),
            (13, 65),
            (15, 1),
            (12, 0),
        ];
        let (at, value) = faults[round % faults.len()];
        for (i, v) in good.into_iter().enumerate() {
            memory.store(8 + i, if i == at { value } else { v });
        }
        let _ = channel.send(&bytes(1, 0), &[]);
        loop {
            bwos::wait(&[bwos::Wait::read(&channel)], None)?;
            if matches!(channel.recv(), Ok(Received::Closed) | Err(_)) {
                dropped += 1;
                break;
            }
        }
    }
    eprintln!("rogue: dropped {dropped} of 220 times");
    Ok(())
}

fn main() -> Res {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "malformed" {
        // Speak nonsense to systemb itself, and expect to be cut off.
        let channel = Channel::inherited()?;
        channel.send(&[0xff; 100], &[])?;
        bwos::wait(&[bwos::Wait::read(&channel)], None)?;
        return match channel.recv()? {
            Received::Closed => Ok(()),
            _ => Err("systemb answered nonsense".into()),
        };
    }
    let mut bus = Bus::connect()?;
    match mode.as_str() {
        "ungranted" => ungranted(&mut bus),
        "records" => records(&mut bus),
        "crash" => std::process::abort(),
        _ => Err(format!("unknown mode {mode}").into()),
    }
}
