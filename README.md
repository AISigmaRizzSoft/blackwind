# BlackWind

A full-stack, system-portable desktop environment, built mainly to flex and troll,
that a COSMIC user should still be able to daily drive.

Status: **M1, the headless skeleton**. A session starts, opens windows, and takes clicks and keys, but only
on a screen in memory. There is nothing to log into yet.

## Try it

Needs Rust on Linux 5.4 or later.

```bash
./check.sh
```

This runs everything CI does, ending with scripted sessions such as
[`click.yaml`](testing/scenarios/click.yaml): start a session, open a window, click it, compare the screen.
After an intended visual change, run `target/debug/bwtest --update SCENARIO.yaml` and look at the new images.

## How it fits together

```
        session.yaml
             |
          systemb ---------------- starts programs, routes calls between them
          /     \
 bw-compositor   components        shell, greeter, tests
          \     /
     shared memory, one per layer  windows, pixels, input
```

| Directory | What it is |
|---|---|
| `libs/bwos` | The only code that calls the operating system |
| `libs/bwbus` | Messages and client for systemb's bus |
| `libs/bwwm` | Shared memory protocol between compositor and interface layers |
| `systemb` | Session broker |
| `compositor` | Windows, focus, input, drawing |
| `layers/native` | Library for BlackWind's own windows |
| `testing` | `bwtest`, its scenarios, and programs for it to run |

A program can only do what its session file grants: `layer` to open windows, `debug` to watch and control
the session. systemb stamps every call with its sender and grants, so programs can't claim others.

## Documents

- [Design thread](docs/design-thread-2026-12-15.pdf): the original design, unchanged
- [Implementation plan](docs/implementation-plan.md): what has to be built, in what order, and what must be decided first
- [Experiment 1](experiments/tasklet-roundtrip/README.md): a working tasklet, with measurements
- [Experiment 2](experiments/button-impersonation/README.md): one GTK4 and one Qt6 app on a shared engine
- [Experiment 3](experiments/lazy-window/README.md): a window the compositor draws from its layout
- [Licensing](LICENSING.md): MIT, except the LGPL toolkit replacements
- [`tools/abi_census.py`](tools/abi_census.py): measures how much of GTK4, libadwaita and Qt6 real apps import
