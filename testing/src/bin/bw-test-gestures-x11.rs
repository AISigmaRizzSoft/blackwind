// SPDX-License-Identifier: MIT
//! Is a touchpad, and X11 apps that want to know what fingers do on it.
#[path = "../mouse.rs"]
mod mouse;

use bwwm::{Gesture, Motion, Touch, FINE, WHOLE};
use mouse::Mouse;
use std::error::Error;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _, DeviceClassData, Fp1616, XIEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

struct App {
    c: RustConnection,
    root: u32,
    window: u32,
}

impl App {
    fn new(title: &str, (w, h): (u16, u16)) -> Res<App> {
        let (c, n) = x11rb::connect(None)?;
        let screen = &c.setup().roots[n];
        let (root, window) = (screen.root, c.generate_id()?);
        let events = EventMask::POINTER_MOTION | EventMask::FOCUS_CHANGE;
        let aux = CreateWindowAux::new().background_pixel(0x40407f).event_mask(events);
        c.create_window(24, window, root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        c.map_window(window)?;
        c.flush()?;
        while !matches!(c.wait_for_event()?, Event::FocusIn(_)) {}
        Ok(App { c, root, window })
    }

    /// Ask for the version with gestures. Says which one it is.
    fn version(&self, minor: u16) -> Res<u16> {
        Ok(self.c.xinput_xi_query_version(2, minor)?.reply()?.minor_version)
    }

    fn select(&self, window: u32, mask: &[u32]) -> Res {
        let mask = mask.iter().map(|m| XIEventMask::from(*m)).collect();
        Ok(self.c.xinput_xi_select_events(window, &[xinput::EventMask { deviceid: 1, mask }])?.check()?)
    }

    /// Whether the pointer says that it can do this.
    fn has_gestures(&self) -> Res<bool> {
        let infos = self.c.xinput_xi_query_device(2u16)?.reply()?.infos;
        Ok(infos[0].classes.iter().any(|c| matches!(c.data, DeviceClassData::Gesture(_))))
    }

    /// What it hears when fingers do this, as text.
    fn after(&self, mouse: &mut Mouse, all: &[Gesture]) -> Res<Vec<String>> {
        self.c.sync()?;
        mouse.gestures(all)?;
        self.c.sync()?;
        let mut heard = vec![];
        let v = |v: Fp1616| v as f64 / 65536.0;
        while let Some(e) = self.c.poll_for_event()? {
            let end = |f: u32| if f & 1 != 0 { "cancelled" } else { "end" }.to_string();
            heard.push(match e {
                Event::XinputGestureSwipeBegin(e) => format!("swipe {} on {}", e.detail, self.name(e.event)),
                Event::XinputGestureSwipeUpdate(e) => {
                    let (raw_x, raw_y) = (v(e.delta_unaccel_x), v(e.delta_unaccel_y));
                    format!("by {} {}, raw {raw_x} {raw_y}", v(e.delta_x), v(e.delta_y))
                }
                Event::XinputGestureSwipeEnd(e) => end(e.flags.into()),
                Event::XinputGesturePinchBegin(e) => {
                    format!("pinch {} on {}, scale {}", e.detail, self.name(e.event), v(e.scale))
                }
                Event::XinputGesturePinchUpdate(e) => {
                    format!("by {} {}, scale {}, turn {}", v(e.delta_x), v(e.delta_y), v(e.scale), v(e.delta_angle))
                }
                Event::XinputGesturePinchEnd(e) => end(e.flags.into()),
                Event::Error(e) => return Err(format!("{e:?}").into()),
                _ => continue,
            });
        }
        Ok(heard)
    }

    fn name(&self, window: u32) -> &'static str {
        if window == self.window {
            "window"
        } else if window == self.root {
            "root"
        } else {
            "another"
        }
    }
}

const PINCH: u32 = 7 << 27;
const SWIPE: [u32; 2] = [3 << 30, 1];
const END: Gesture = Gesture::End { cancelled: false };

fn begin(touch: Touch, fingers: u32) -> Gesture {
    Gesture::Begin { touch, fingers }
}

fn go(x: i32, y: i32) -> Gesture {
    Gesture::Move(Motion { x, y, raw_x: 2 * x, raw_y: 2 * y })
}

fn turn(scale: i32, angle: i32) -> Gesture {
    Gesture::Turn { scale: (scale * WHOLE / 4) as u32, angle: angle * WHOLE / 4 }
}

fn run() -> Res {
    let mouse = &mut Mouse::connect()?;
    let other = App::new("Other", (120, 80))?;
    let app = App::new("Fingers", (300, 200))?;
    check!(other.version(2)? == 2 && !other.has_gestures()?, "older apps don't hear of it");
    check!(app.version(4)? == 4 && app.has_gestures()?, "newer ones do");

    check!(app.select(app.window, &[2 << 27]).is_err(), "not only some of the events");
    check!(app.select(app.window, &[3 << 30]).is_err(), "nor without the end");
    app.select(app.window, &[PINCH | SWIPE[0], SWIPE[1]])?;
    let masks = app.c.xinput_xi_get_selected_events(app.window)?.reply()?.masks;
    let words: Vec<u32> = masks[0].mask.iter().map(|m| (*m).into()).collect();
    check!(words == [PINCH | SWIPE[0], SWIPE[1]], "it knows what was selected, {words:?}");
    check!(other.select(app.window, &SWIPE).is_err(), "another app can't");
    other.version(4)?;
    other.select(other.root, &SWIPE)?;

    mouse.go_to((320, 200))?;
    let all = [begin(Touch::Swipe, 3), go(FINE / 2, -FINE), go(FINE, 0), END];
    let h = app.after(mouse, &all)?;
    let should = ["swipe 3 on window", "by 0.5 -1, raw 1 -2", "by 1 0, raw 2 0", "end"];
    check!(h == should, "three fingers swipe, {h:?}");
    let h = other.after(mouse, &all)?;
    check!(h.is_empty(), "others can't watch that, {h:?}");
    app.after(mouse, &[])?;
    let cancel = Gesture::End { cancelled: true };
    let h = app.after(mouse, &[begin(Touch::Pinch, 2), turn(5, 2), go(0, 0), turn(8, -1), go(FINE, 0), cancel])?;
    let should =
        ["pinch 2 on window, scale 1", "by 0 0, scale 1.25, turn 0.5", "by 1 0, scale 2, turn -0.25", "cancelled"];
    check!(h == should, "two fingers pinch, {h:?}");
    let h = app.after(mouse, &[begin(Touch::Hold, 4), END, go(FINE, 0), END])?;
    check!(h.is_empty(), "there is nothing for fingers that rest, {h:?}");

    app.after(mouse, &[begin(Touch::Swipe, 3)])?;
    mouse.go_to((2, 2))?;
    mouse.update()?;
    let h = app.after(mouse, &[go(FINE, 0), END])?;
    check!(h == ["by 1 0, raw 2 0", "end"], "goes on elsewhere, and after an update, {h:?}");
    mouse.go_to((320, 200))?;

    // On the root instead, and with the pointer grabbed.
    app.select(app.window, &[0])?;
    app.select(app.root, &[PINCH])?;
    let h = app.after(mouse, &[begin(Touch::Pinch, 2), END])?;
    check!(h == ["pinch 2 on root, scale 1", "end"], "it goes up to the root, {h:?}");
    let how = GrabMode::ASYNC;
    let owner = xinput::GrabOwner::NO_OWNER;
    let status = app.c.xinput_xi_grab_device(app.window, 0u32, 0u32, 2u16, how, how, owner, &SWIPE)?.reply()?.status;
    check!(status == GrabStatus::SUCCESS, "grabs the pointer");
    let h = app.after(mouse, &[begin(Touch::Swipe, 4), END, begin(Touch::Pinch, 2), END])?;
    check!(h == ["swipe 4 on window", "end"], "gets what it grabbed, {h:?}");
    app.c.xinput_xi_ungrab_device(0u32, 2u16)?;

    app.after(mouse, &[begin(Touch::Pinch, 2)])?;
    app.c.unmap_window(app.window)?;
    app.c.sync()?;
    let h = app.after(mouse, &[])?;
    check!(h == ["cancelled"], "ends with the window, {h:?}");
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}
