// SPDX-License-Identifier: MIT
//! The operation under test: write one message to a shared ring.
use std::sync::atomic::{AtomicU64, Ordering::*};

pub const SLOTS: usize = 1024;

#[repr(C)]
pub struct Ring {
    pub head: AtomicU64,
    pub slots: [[AtomicU64; 2]; SLOTS],
}

pub type PushFn = unsafe extern "C" fn(*const Ring, u64);

#[link_section = "tasklet_ro"]
static KEYS: [u64; 4] = [3, 5, 7, 11];

#[inline(never)]
#[link_section = "tasklet_text"]
pub extern "C" fn checksum(v: u64) -> u64 {
    v.wrapping_mul(KEYS[(v & 3) as usize])
}

/// Has two dependencies, a helper function and a constant table.
/// The caller must not have more than `SLOTS` messages outstanding.
#[inline(never)]
#[link_section = "tasklet_text"]
pub unsafe extern "C" fn push(ring: *const Ring, v: u64) {
    let r = &*ring;
    let h = r.head.load(Relaxed);
    let slot = &r.slots[h as usize % SLOTS];
    slot[0].store(v, Relaxed);
    slot[1].store(checksum(v), Relaxed);
    r.head.store(h.wrapping_add(1), Release);
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Must be refused: writes a global.
#[inline(never)]
#[link_section = "tasklet_text"]
pub extern "C" fn bad_global() {
    COUNTER.fetch_add(1, Relaxed);
}

/// Must be refused: calls a library.
#[inline(never)]
#[link_section = "tasklet_text"]
pub extern "C" fn bad_import() -> i32 {
    unsafe { libc::getpid() }
}
