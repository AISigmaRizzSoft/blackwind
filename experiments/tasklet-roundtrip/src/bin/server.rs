// SPDX-License-Identifier: MIT
//! Extracts the tasklet, starts the app, consumes what it sends.
use std::io::{Read, Write};
use std::os::{fd::OwnedFd, unix::net::UnixStream};
use std::process::Command;
use std::sync::atomic::Ordering::*;
use tasklet_roundtrip::{extract::extract, push::*, sys, Msg, END, VALUE};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (name, f) in [("bad_global", bad_global as *const ()), ("bad_import", bad_import as *const ())] {
        let why = extract(f).err().ok_or(format!("{name} was not refused"))?;
        println!("refused  {why}");
    }
    let t = extract(push as *const ())?;
    println!("built    {} bytes from {:?}", t.code.len(), t.parts);

    let (mut sock, theirs) = UnixStream::pair()?;
    let app = std::env::current_exe()?.with_file_name("app");
    let mut child = Command::new(app).args(std::env::args().skip(1)).stdin(OwnedFd::from(theirs)).spawn()?;

    let shared = sys::memfd(0)?;
    shared.set_len(size_of::<Ring>() as u64)?;
    let ring = unsafe { &*sys::map(&shared, size_of::<Ring>(), libc::PROT_READ | libc::PROT_WRITE)?.cast::<Ring>() };
    sys::send(&sock, t.entry as u64, &sys::sealed_code(&t.code)?)?;
    sys::send(&sock, 0, &shared)?;

    let (mut sum, mut tail) = (0u64, 0u64);
    let mut buf = [0u8; 16 * 256];
    let mut have = 0;
    loop {
        let n = sock.read(&mut buf[have..])?;
        if n == 0 {
            break;
        }
        have += n;
        let whole = have / 16 * 16;
        for m in buf[..whole].chunks_exact(16) {
            let m: Msg = [0, 8].map(|i| u64::from_le_bytes(m[i..i + 8].try_into().unwrap()));
            if m[0] == VALUE {
                sum = sum.wrapping_add(m[1]);
            } else if m[0] == END {
                let head = ring.head.load(Acquire);
                // Shared memory is written by the app, so check it.
                if head.wrapping_sub(tail) > SLOTS as u64 {
                    return Err("ring overrun".into());
                }
                while tail != head {
                    let s = &ring.slots[tail as usize % SLOTS];
                    let v = s[0].load(Relaxed);
                    if s[1].load(Relaxed) != checksum(v) {
                        return Err("bad checksum".into());
                    }
                    sum = sum.wrapping_add(v);
                    tail = tail.wrapping_add(1);
                }
                sock.write_all(&sum.to_le_bytes())?;
                sum = 0;
            }
        }
        buf.copy_within(whole..have, 0);
        have -= whole;
    }
    if !child.wait()?.success() {
        return Err("app failed".into());
    }
    Ok(())
}
