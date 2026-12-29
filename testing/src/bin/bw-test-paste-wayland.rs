// SPDX-License-Identifier: MIT
//! A Wayland tool without a window that copies something and reads the clipboard twice, again and again as a new app
//! each time. It writes to a file what it got.
//!
//!     bw-test-paste-wayland FILE TIMES
use std::error::Error;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{delegate_noop, event_created_child, globals::*, Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

const TYPE: &str = "text/plain;charset=utf-8";
type Res<T> = Result<T, Box<dyn Error>>;

#[derive(Default)]
struct App {
    copied: Option<ExtDataControlOfferV1>,
}

fn connect() -> Res<(EventQueue<App>, ExtDataControlManagerV1, ExtDataControlDeviceV1)> {
    let connection = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<App>(&connection)?;
    let q = &queue.handle();
    let seat: WlSeat = globals.bind(q, 1..=1, ())?;
    let manager: ExtDataControlManagerV1 = globals.bind(q, 1..=1, ())?;
    let device = manager.get_data_device(&seat, q, ());
    Ok((queue, manager, device))
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, times] = &args[..] else { return Err("usage: bw-test-paste-wayland FILE TIMES".into()) };
    let mut file = File::create(file)?;
    let (mut queue, manager, device) = connect()?;
    let source = manager.create_data_source(&queue.handle(), ());
    source.offer(TYPE.into());
    device.set_selection(Some(&source));
    queue.roundtrip(&mut App::default())?;
    std::thread::spawn(move || {
        let mut app = App::default();
        while queue.blocking_dispatch(&mut app).is_ok() {}
    });
    let mut lines = 0;
    for _ in 0..times.parse()? {
        let mut app = App::default();
        let (mut queue, ..) = connect()?;
        while app.copied.is_none() {
            queue.blocking_dispatch(&mut app)?;
        }
        for _ in 0..2 {
            let (mut from, to) = std::io::pipe()?;
            app.copied.as_ref().unwrap().receive(TYPE.into(), to.as_fd());
            queue.flush()?;
            drop(to);
            let mut text = String::new();
            from.read_to_string(&mut text)?;
            lines += 1;
            writeln!(file, "{lines} got {}", if text.is_empty() { "nothing" } else { &text })?;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

impl Dispatch<ExtDataControlDeviceV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_device_v1::Event::Selection { id } = event {
            app.copied = id;
        }
    }

    event_created_child!(App, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlSourceV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_source_v1::Event::Send { fd, .. } = event {
            let _ = File::from(fd).write_all(b"a secret");
        }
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
delegate_noop!(App: ExtDataControlManagerV1);
delegate_noop!(App: ignore ExtDataControlOfferV1);
