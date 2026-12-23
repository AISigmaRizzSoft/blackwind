# Experiment 1: tasklet round trip

**Question:** can a Rust program extract a marked function from itself, have another process install
and call it, and is that faster than the alternatives?

**Answer:** yes, it works. It is much faster than one message per operation, but no faster than
batching messages or using an ordinary shared memory ring.

```bash
cargo build --release && ./target/release/server
```

Linux x86-64 only. Takes about ten seconds. Pass a number to change the frames per run (default 1,500).

## What it does

1. `server` finds `push` in its own executable, follows its relocations to a helper function and a
   constant table, and packs all three into 128 bytes.
2. It sends them in a sealed memory file. `app` checks the seals, maps the file read+execute without
   the system's dynamic loader, and calls it.
3. The tasklet writes messages to shared memory. `server` validates and sums them.
4. Functions that write a global or call a library are refused, with the reason.

## Results

Microseconds per frame: send N messages, wake the server, wait for its reply. Range of the medians
from four runs on a 4-core cloud VM with rustc 1.97.

| | 1 message | 16 messages | 200 messages |
|---|---:|---:|---:|
| One write per message | 20–25 | 31–43 | 185–198 |
| One batched write | 19–22 | 20–28 | 24–29 |
| Ring, app's own code | 19–23 | 19–26 | 28–29 |
| Ring, tasklet | 19–23 | 19–29 | 28–33 |

A single push costs 2–3 ns either way.

## What this means

- Waking the other process costs about 20 µs here and dominates everything else. **Avoiding wakeups is
  the saving**, and tasklets, rings and batching all do that.
- The tasklet's own advantage is that the server supplies the code, so it can change its shared memory
  format without breaking apps.
- Not tested: larger messages, operations needing no reply, a server that polls, real hardware.

## Findings for the real libtasklet

- `--emit-relocs` works with rustc and its bundled LLD linker.
- rustc calls even functions in the same crate through the global offset table, which the receiver
  doesn't have. The extractor must rewrite those calls to direct ones, as a linker would.
- The tasklet source must be built with overflow checks and debug assertions off. They call into the
  standard library, which a tasklet cannot do.
- The executable must keep its symbol table, because the extractor needs function sizes. Another
  reason to do extraction in a build step.
