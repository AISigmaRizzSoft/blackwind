// SPDX-License-Identifier: MIT
//! A Wayland app that writes to a file when the user is away for 1.5 seconds and when they are back, once in the usual
//! way and once by input alone. Ends if that comes too early or twice.
//!
//!     bw-test-idle-wayland FILE
use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::time::{Duration, Instant};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

const AFTER: Duration = Duration::from_millis(1500);

struct App {
    file: File,
    lines: usize,
    /// For each of both: whether it is away, and since when it isn't.
    away: [bool; 2],
    since: [Instant; 2],
}

fn main() -> Result<(), Box<dyn Error>> {
    let file = File::create(std::env::args().nth(1).ok_or("which file?")?)?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let q = &queue.handle();
    let seat: WlSeat = globals.bind(q, 1..=1, ())?;
    let notifier: ExtIdleNotifierV1 = globals.bind(q, 2..=2, ())?;
    let mut app = App { file, lines: 0, away: [false; 2], since: [Instant::now(); 2] };
    let after = AFTER.as_millis() as u32;
    notifier.get_idle_notification(after, &seat, q, 0);
    notifier.get_input_idle_notification(after, &seat, q, 1);
    // They go on without it, and without this one.
    notifier.get_idle_notification(0, &seat, q, 0).destroy();
    notifier.destroy();
    loop {
        queue.blocking_dispatch(&mut app)?;
    }
}

impl Dispatch<ExtIdleNotificationV1, usize> for App {
    fn event(
        app: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        which: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let away = matches!(event, ext_idle_notification_v1::Event::Idled);
        assert!(app.away[*which] != away, "told twice");
        // The last use may be told a little later, but not by more than a second.
        let early = away && app.since[*which].elapsed() + Duration::from_secs(1) < AFTER;
        assert!(!early, "away too early");
        (app.away[*which], app.since[*which]) = (away, Instant::now());
        app.lines += 1;
        let (name, state) = (["usual", "input"][*which], if away { "away" } else { "back" });
        writeln!(app.file, "{} {name} {state}", app.lines).unwrap();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(App: ignore WlSeat);
delegate_noop!(App: ExtIdleNotifierV1);
