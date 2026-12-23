# BlackWind

A full-stack, system-portable desktop environment, built mainly to flex and troll,
that a COSMIC user should still be able to daily drive.

Status: **planning and experiments**. There is no desktop code yet.
The core will be Rust, with C++ for the Qt6 interface.

- [Design thread](docs/design-thread-2026-12-15.pdf): the original design, unchanged
- [Implementation plan](docs/implementation-plan.md): what has to be built, in what order, and what must be decided first
- [Experiment 1](experiments/tasklet-roundtrip/README.md): a working tasklet, with measurements
- [Experiment 2](experiments/button-impersonation/README.md): one GTK4 and one Qt6 app on a shared engine
- [Experiment 3](experiments/lazy-window/README.md): a window the compositor draws from its layout
- [Licensing](LICENSING.md): MIT, except the LGPL toolkit replacements
- [`tools/abi_census.py`](tools/abi_census.py): measures how much of GTK4, libadwaita and Qt6 real apps import
