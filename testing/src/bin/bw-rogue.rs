// SPDX-License-Identifier: MIT
//! Misbehaves on purpose. Exits with 0 if everything it tried was contained.
//!
//!     bw-rogue ungranted | records | malformed | crash
use bwbus::{map, Bus, Value};
use bwos::gpu::{GraphicsMemory, Layout};
use bwos::{Access, Channel, Received, SharedMemory};
use std::io::ErrorKind;
use std::time::Duration;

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
        ("compositor", "habits"),
        ("compositor", "lock"),
        ("compositor", "unlock"),
        ("compositor", "stay-awake"),
        ("systemb", "programs"),
        ("systemb", "apps"),
        ("systemb", "start-app"),
        ("systemb", "offer-apps"),
        ("systemb", "start-service"),
        ("systemb", "end-session"),
    ] {
        match bus.call(to, member, map([]), &[]) {
            Err(e) if e.to_string().contains("grant") => {}
            Err(e) => return Err(format!("{to} {member}: unexpected refusal: {e}").into()),
            Ok(_) => return Err(format!("{to} {member} was allowed").into()),
        }
    }
    if bus.call("compositor", "screenshot", map([("separate", true.into())]), &[]).is_ok() {
        return Err("it got the pictures of all windows".into());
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
            // About holding the pointer, which takes four more numbers, or doesn't get them.
            let mut hold = bytes(20 + random(3), [random(4), u32::MAX][random(2) as usize]);
            hold.extend((0..random(6)).flat_map(|_| [random(4), 1 << 31, u32::MAX][random(3) as usize].to_le_bytes()));
            if random(3) == 0 && channel.send(&hold, &[]).is_err() {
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

/// Where a record has its inlay.
const INLAY_AT: usize = 58;

/// Pictures in graphics memory that don't fit into their window or aren't any.
fn inlays(bus: &mut Bus) -> Res {
    let l = Layout { width: 32, height: 16, offset: 8, stride: 200 };
    // The layout that is claimed, then buffer and place of the inlay.
    let good = ([32, 16, 8, 200], [2, 32, 48]);
    let cases = [
        ("the edge", good, true),
        ("too far right", (good.0, [2, 33, 48]), false),
        ("too far down", (good.0, [2, 32, 49]), false),
        ("very far", (good.0, [2, u32::MAX, u32::MAX - 15]), false),
        ("an unknown one", (good.0, [3, 0, 0]), false),
        ("shared memory", (good.0, [1, 0, 0]), false),
        ("nothing", ([0, 16, 8, 200], good.1), false),
        ("lines that overlap", ([51, 16, 8, 200], good.1), false),
        ("more than there is", ([32, 1000, 8, 200], good.1), false),
        ("far more", ([32, u32::MAX, u32::MAX, u32::MAX], good.1), false),
    ];
    for (name, (layout, inlay), fine) in cases {
        let (_, mut h) = bus.call("compositor", "connect-layer", map([]), &[])?;
        let channel = Channel::from_handle(h.remove(2));
        let records = SharedMemory::open(h.remove(0), Access::ReadWrite)?;
        let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let (pixels, memory) = (SharedMemory::create(64 * 64 * 4)?, GraphicsMemory::plain(l)?);
        channel.send(&bytes(&[2, 1, 0]), &[&pixels.handle()?])?;
        channel.send(&bytes(&[[16, 2, 0].as_slice(), &layout].concat()), &[&memory.to_send()?])?;
        for (i, v) in [2, 1 | 512, 64, 64, 1, 1, 0, 0, 0, 0, 0, 0, 64, 64, 0, 0, 64, 64].into_iter().enumerate() {
            records.store(8 + i, v);
        }
        inlay.into_iter().enumerate().for_each(|(i, v)| records.store(8 + INLAY_AT + i, v));
        // It may be gone already.
        let _ = channel.send(&bytes(&[1, 0, 0]), &[]);
        let limit = Duration::from_millis(if fine { 300 } else { 5000 });
        let mut kept = true;
        while kept && bwos::wait(&[bwos::Wait::read(&channel)], Some(limit))?[0] {
            kept = !matches!(channel.recv(), Ok(Received::Closed) | Err(_));
        }
        if kept != fine {
            return Err(format!("an inlay with {name}: kept is {kept}").into());
        }
    }
    eprintln!("rogue: inlays are checked");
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
        "records" => records(&mut bus).and_then(|_| inlays(&mut bus)),
        "crash" => std::process::abort(),
        _ => Err(format!("unknown mode {mode}").into()),
    }
}
