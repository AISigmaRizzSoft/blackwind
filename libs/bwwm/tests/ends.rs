// SPDX-License-Identifier: MIT
//! Both ends in one program, through the shared library.
use bwos::gpu::{GraphicsMemory, Layout};
use bwos::{Access, SharedMemory};
use bwwm::wire::{EVENTS, EVENTS_BEHIND};
use bwwm::*;
use std::rc::Rc;

fn pair() -> (Server, Client) {
    let (s, h) = Server::new().unwrap();
    (s, Client::new(h).unwrap())
}

#[test]
fn records_round_trip() {
    let (s, c) = pair();
    assert_eq!(s.read(5), Slot::Unused);
    let area = |x| Area { x, y: x + 1, w: x + 2, h: x + 3 };
    let popup = Some(Popup { parent: 7, x: -8, y: 9 });
    let title = "Hé".into();
    let r = Record {
        width: 3,
        height: 4,
        buffer: 5,
        serial: 6,
        content: 60,
        changed: Area { x: 64, y: 65, w: 66, h: 67 },
        inlay: Some(Inlay { buffer: 61, x: 62, y: 63, alpha: true }),
        alpha: true,
        geometry: area(10),
        input: area(20),
        popup,
        owner: None,
        shell: Some(Shell { level: Level::Overlay, x: -3, y: 4, keyboard: true, hides: 9, held: true }),
        place: Some(Place { x: -5, y: 6, count: 7 }),
        passive: true,
        above: true,
        grip: true,
        least: (70, 71),
        most: (72, 73),
        app: "a.b".into(),
        title,
    };
    c.write(5, &r);
    c.commit(5).unwrap();
    assert!(matches!(s.next_request().unwrap(), Some(Request::Commit { window: 5 })));
    assert_eq!(s.read(5), Slot::Used(r));
    c.remove(5).unwrap();
    assert!(matches!(s.next_request().unwrap(), Some(Request::Remove { window: 5 })));
    assert_eq!(s.read(5), Slot::Unused);
}

#[test]
fn graphics_memory_is_kept_as_long_as_it_shows() {
    let (mut s, mut c) = pair();
    let layout = Layout { width: 3, height: 2, offset: 8, stride: 16 };
    let memory = Rc::new(GraphicsMemory::plain(layout).unwrap());
    let n = c.lend(&memory).unwrap().unwrap();
    assert_eq!(c.lend(&memory).unwrap(), Some(n));
    let Some(Request::Lend { buffer, memory: sent, layout: same }) = s.next_request().unwrap() else { panic!() };
    assert_eq!((buffer, same), (n, layout));
    let same = GraphicsMemory::receive(sent, same).unwrap();
    assert!(s.next_request().unwrap().is_none());

    let app = Rc::downgrade(&memory);
    c.keep(4, 1, Some(memory));
    c.keep(4, 2, None);
    for (serial, there) in [(1, true), (2, false)] {
        assert!(s.push(Event::Presented { window: 4, serial }));
        while c.next_event().unwrap().is_some() {}
        assert_eq!(app.upgrade().is_some(), there);
    }
    assert!(matches!(s.next_request().unwrap(), Some(Request::Detach { buffer }) if buffer == n));
    // Lines that overlap or don't fit.
    for (stride, height) in [(11, 2), (16, 3)] {
        let handle = same.to_send().unwrap();
        assert!(GraphicsMemory::receive(handle, Layout { stride, height, ..layout }).is_err());
    }
}

#[test]
fn offers() {
    let (mut s, mut c) = pair();
    let names = ["text/plain", "a\nb", "", "x"].map(String::from);
    c.offer(Kind::Selected, 7, &names).unwrap();
    let Some(Request::Offer { kind: Kind::Selected, source: 7, formats }) = s.next_request().unwrap() else { panic!() };
    assert!(s.offer(Kind::Selected, 9, 0, &formats));
    assert_eq!(c.next_event().unwrap(), Some(Event::Offer { kind: Kind::Selected, offer: 9, source: 0 }));
    assert_eq!(c.formats(Kind::Selected, 9).unwrap(), ["text/plain", "x"]);
    assert!(c.formats(Kind::Selected, 8).is_none() && c.formats(Kind::Copied, 0).is_none());
    // Too many are cut between two.
    assert!(s.offer(Kind::Copied, 10, 0, &["12345"; 5000].join("\n")));
    let some = c.formats(Kind::Copied, 10).unwrap();
    assert!(some.len() > 1000 && some.iter().all(|f| f == "12345"));

    let (_, to) = bwos::pipe().unwrap();
    let to = to.into_handle();
    c.paste(9, "x", &to).unwrap();
    assert!(matches!(s.next_request().unwrap(), Some(Request::Paste { offer: 9, format, .. }) if format == "x"));
    s.paste(Kind::Copied, 3, "y", &to);
    assert_eq!(c.next_event().unwrap(), Some(Event::Offer { kind: Kind::Copied, offer: 10, source: 0 }));
    assert!(matches!(c.next_paste(), Some(p) if (p.source, &p.format[..]) == (3, "y")));
    c.pointer_image(5, (32, 128), (1, 2)).unwrap();
    let r = s.next_request().unwrap();
    assert!(matches!(r, Some(Request::PointerImage { buffer: 5, size: (32, 128), hot: (1, 2) })));
    assert!(c.icon(3, (2, 2), &[7; 4]).unwrap());
    let r = s.next_request().unwrap();
    let Some(Request::Icon { window: 3, icon: Some((2, memory)) }) = r else { panic!() };
    let mut pixels = [0; 4];
    bwos::SharedMemory::open(memory, bwos::Access::ReadOnly).unwrap().copy_out(0, &mut pixels);
    assert_eq!(pixels, [7; 4]);
    assert!(c.icon(3, (0, 0), &[]).unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::Icon { window: 3, icon: None })));
    assert!(c.watch_clipboard().unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::WatchClipboard)));
    assert!(c.watch_motion(true).unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::WatchMotion { on: true })));
    let area = Area { x: 1, y: 2, w: 3, h: 4 };
    for hold in [None, Some(Hold::Inside), Some(Hold::Still)] {
        assert!(c.hold(5, hold, area).unwrap());
        assert!(
            matches!(s.next_request().unwrap(), Some(Request::Hold { window: 5, hold: h }) if h == hold.map(|h| (h, area)))
        );
    }
    assert!(c.shift_pointer(5, -6, 7).unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::ShiftPointer { window: 5, by: (-6, 7) })));
    assert!(c.stay_awake(5, true).unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::StayAwake { window: 5, on: true })));
    assert!(c.watch_use(true).unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::WatchUse { on: true })));
    assert!(c.take_keys(5, true).unwrap());
    assert!(matches!(s.next_request().unwrap(), Some(Request::TakeKeys { window: 5, on: true })));
}

#[test]
fn long_titles_are_cut_between_characters() {
    let (s, c) = pair();
    c.write(0, &Record { title: "é".repeat(40), ..Default::default() });
    assert!(matches!(s.read(0), Slot::Used(r) if r.title == "é".repeat(32)));
    c.write(0, &Record { title: format!("a{}", "é".repeat(40)), ..Default::default() });
    assert!(matches!(s.read(0), Slot::Used(r) if r.title == format!("a{}", "é".repeat(31))));
}

#[test]
fn half_written_records_are_never_seen() {
    let (s, c) = pair();
    let done = std::sync::atomic::AtomicBool::new(false);
    let mut seen = 0;
    // Shared memory is used from two processes in practice; the pointers
    // inside are not Sync, so send the client over whole.
    struct Movable(Client);
    unsafe impl Send for Movable {}
    let c = Movable(c);
    std::thread::scope(|scope| {
        let done = &done;
        scope.spawn(move || {
            let c = c;
            for i in 0..200_000u32 {
                c.0.write(0, &Record { width: i, height: i, buffer: i, serial: i, ..Default::default() });
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        while !done.load(std::sync::atomic::Ordering::Relaxed) {
            if let Slot::Used(r) = s.read(0) {
                assert!(r.width == r.height && r.height == r.buffer && r.buffer == r.serial, "torn: {r:?}");
                seen += 1;
            }
        }
    });
    assert!(seen > 0);
}

#[test]
fn events_arrive_in_order_and_a_stuck_layer_is_noticed() {
    let (mut s, mut c) = pair();
    for i in 0..1000 {
        assert!(s.push(Event::Key { window: 1, code: i, pressed: true }));
        s.flush();
        assert_eq!(c.next_event().unwrap(), Some(Event::Key { window: 1, code: i, pressed: true }));
    }
    assert_eq!(c.next_event().unwrap(), None);
    // Movement alone never fills the ring.
    for _ in 0..2 * EVENTS {
        assert!(s.push(Event::PointerMove { window: 0, x: -1, y: 2 }));
    }
    let taken = (0..2 * EVENTS).take_while(|_| s.push(Event::Close { window: 0 })).count();
    assert_eq!(taken as u32, EVENTS - EVENTS_BEHIND);
}

#[test]
fn layer_cannot_open_events_for_writing() {
    let (_s, mut h) = Server::new().unwrap();
    assert!(SharedMemory::open(h.remove(1), Access::ReadWrite).is_err());
}
