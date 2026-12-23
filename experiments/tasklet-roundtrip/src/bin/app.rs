// SPDX-License-Identifier: MIT
//! Installs the tasklet it is sent, then times it against the alternatives.
use std::io::{Read, Write};
use std::os::{fd::{FromRawFd, OwnedFd}, unix::net::UnixStream};
use std::time::Instant;
use tasklet_roundtrip::{push::*, sys, END, VALUE};

const NAMES: [&str; 4] = ["one write per message", "one batched write", "ring, app's own code", "ring, tasklet"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let frames: u32 = std::env::args().nth(1).map_or(Ok(1_500), |a| a.parse())?;
    let mut sock = UnixStream::from(unsafe { OwnedFd::from_raw_fd(0) });

    let (entry, file) = sys::recv(&sock)?;
    let len = file.metadata()?.len() as usize;
    if !sys::is_sealed(&file) || entry as usize >= len {
        return Err("tasklet refused".into());
    }
    let code = sys::map(&file, len, libc::PROT_READ | libc::PROT_EXEC)?;
    let tasklet: PushFn = unsafe { std::mem::transmute(code.add(entry as usize)) };
    let (_, shared) = sys::recv(&sock)?;
    let ring = sys::map(&shared, size_of::<Ring>(), libc::PROT_READ | libc::PROT_WRITE)?.cast::<Ring>();
    println!("mapped   tasklet at {:p}; the app's own copy is at {:p}\n", tasklet, push as PushFn);

    println!("{:24}{:>14}{:>14}{:>14}", "median us per frame", "1 message", "16 messages", "200 messages");
    let mut table = [[0.0; 3]; 4];
    for (col, count) in [1u64, 16, 200].into_iter().enumerate() {
        let mut runs = [const { Vec::new() }; 4];
        for round in 0..9 {
            for i in 0..4 {
                let mode = (i + round) % 4; // rotate so drift hits every mode
                let start = Instant::now();
                for f in 0..frames {
                    frame(&mut sock, mode, count, f as u64, ring, tasklet)?;
                }
                runs[mode].push(start.elapsed().as_secs_f64() * 1e6 / frames as f64);
            }
        }
        for (mode, r) in runs.iter_mut().enumerate() {
            r.sort_by(f64::total_cmp);
            table[mode][col] = r[r.len() / 2];
        }
    }
    for (name, row) in NAMES.iter().zip(table) {
        println!("{name:24}{:14.2}{:14.2}{:14.2}", row[0], row[1], row[2]);
    }

    // Cost of the push alone, with no server involved.
    let scratch = sys::memfd(0)?;
    scratch.set_len(size_of::<Ring>() as u64)?;
    let r = sys::map(&scratch, size_of::<Ring>(), libc::PROT_READ | libc::PROT_WRITE)?.cast::<Ring>();
    let n = frames as u64 * 500;
    println!();
    for (name, f) in [("app's own code", push as PushFn), ("tasklet", tasklet)] {
        let f = std::hint::black_box(f);
        let start = Instant::now();
        (0..n).for_each(|v| unsafe { f(r, v) });
        println!("push alone, {name:16}{:6.2} ns", start.elapsed().as_secs_f64() * 1e9 / n as f64);
    }
    Ok(())
}

/// Send `count` values and wait for the server to confirm their sum.
fn frame(sock: &mut UnixStream, mode: usize, count: u64, seed: u64, ring: *const Ring, tasklet: PushFn)
    -> Result<(), Box<dyn std::error::Error>> {
    let encode = |kind: u64, v: u64| {
        let mut b = [0u8; 16];
        b[..8].copy_from_slice(&kind.to_le_bytes());
        b[8..].copy_from_slice(&v.to_le_bytes());
        b
    };
    let end = encode(END, 0);
    let values = seed..seed + count;
    match mode {
        0 => {
            for v in values.clone() {
                sock.write_all(&encode(VALUE, v))?;
            }
            sock.write_all(&end)?;
        }
        1 => {
            let mut b = [0u8; 16 * 201];
            let mut n = 0;
            for v in values.clone() {
                b[n..n + 16].copy_from_slice(&encode(VALUE, v));
                n += 16;
            }
            b[n..n + 16].copy_from_slice(&end);
            sock.write_all(&b[..n + 16])?;
        }
        _ => {
            let f = if mode == 2 { push as PushFn } else { tasklet };
            for v in values.clone() {
                unsafe { f(ring, v) };
            }
            sock.write_all(&end)?;
        }
    }
    let mut reply = [0u8; 8];
    sock.read_exact(&mut reply)?;
    if u64::from_le_bytes(reply) != values.sum::<u64>() {
        return Err("server saw different data".into());
    }
    Ok(())
}
