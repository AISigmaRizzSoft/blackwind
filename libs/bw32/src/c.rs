// SPDX-License-Identifier: MIT
//! The same for programs in C, as declared in `include/bw32.h`.
//!
//! Everything returns -1 or 0 if it fails, and nothing panics into C.
use crate::keyboard::{Held, Keys, Typed, DEAD};
use crate::{Client, Drag, Frame, Layered, Notice, Pointer, Rect, Request, Show, State};
use bwos::unix::{from_fd, into_fd};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::Duration;

/// Must be the same as in the header.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl From<CRect> for Rect {
    fn from(r: CRect) -> Rect {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

impl From<Rect> for CRect {
    fn from(r: Rect) -> CRect {
        CRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

#[repr(C)]
struct CState {
    owner: u32,
    style: u32,
    ex_style: u32,
    window: CRect,
    client: CRect,
    frame_top: u32,
    frame_side: u32,
    seen: u32,
}

#[repr(C)]
struct CNotice {
    kind: u32,
    window: u32,
    x: i32,
    y: i32,
    rect: CRect,
    real_width: u32,
    real_height: u32,
    on: u32,
    number: u32,
    scan: u32,
    edges: u32,
    fd: c_int,
    text: [c_char; 4096],
}

struct Shared {
    client: Client,
    /// The last [`Notice::Keyboard`], and an accent that waits for a letter.
    keys: Mutex<(Keys, Option<char>)>,
}

fn guard<T>(fail: T, f: impl FnOnce() -> Option<T>) -> T {
    catch_unwind(AssertUnwindSafe(f)).ok().flatten().unwrap_or(fail)
}

/// # Safety
/// Null, or a text with an end.
unsafe fn text(from: *const c_char) -> Option<String> {
    (!from.is_null()).then(|| unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned())
}

/// # Safety
/// From [`bw32_connect`], like all others here.
unsafe fn shared<'a>(at: *const c_void) -> Option<&'a Shared> {
    unsafe { at.cast::<Shared>().as_ref() }
}

fn done(r: std::io::Result<()>) -> Option<c_int> {
    r.ok().map(|_| 0)
}

unsafe fn send(at: *const c_void, request: impl FnOnce() -> Option<Request>) -> c_int {
    guard(-1, || done(unsafe { shared(at) }?.client.send(&request()?)))
}

/// # Safety
/// See the header for this and all that follow.
#[no_mangle]
unsafe extern "C" fn bw32_connect(display: *const c_char, session: u64, name: *const c_char) -> *mut c_void {
    guard(std::ptr::null_mut(), || {
        let client = Client::connect(&unsafe { text(display) }?, session, &unsafe { text(name) }?).ok()?;
        Some(Box::into_raw(Box::new(Shared { client, keys: Default::default() })).cast())
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_session(at: *const c_void) -> u64 {
    guard(0, || Some(unsafe { shared(at) }?.client.session))
}

#[no_mangle]
unsafe extern "C" fn bw32_fd(at: *const c_void) -> c_int {
    guard(-1, || Some(unsafe { shared(at) }?.client.fd()))
}

#[no_mangle]
unsafe extern "C" fn bw32_next(at: *const c_void, to: *mut CNotice, time: c_int) -> c_int {
    guard(-1, || {
        let (s, to) = (unsafe { shared(at) }?, unsafe { to.as_mut() }?);
        let time = u64::try_from(time).ok().map(Duration::from_millis);
        let Some((notice, handle)) = s.client.next(time).ok()? else { return Some(0) };
        // All zeros is fine for it.
        *to = unsafe { std::mem::zeroed() };
        to.fd = handle.map_or(-1, into_fd);
        let put = |to: &mut [c_char], text: &str| {
            let n = text.len().min(to.len() - 1);
            to.iter_mut().zip(&text.as_bytes()[..n]).for_each(|(t, b)| *t = *b as c_char);
        };
        match notice {
            Notice::Welcome { .. } => {}
            Notice::Screen { width, height, real, work } => {
                (to.kind, to.x, to.y, to.rect) = (1, width as i32, height as i32, work.into());
                (to.real_width, to.real_height) = real;
            }
            Notice::Keyboard(keys) => {
                to.kind = 2;
                s.keys.lock().ok()?.0 = keys;
            }
            Notice::Focus { window, focused } => (to.kind, to.window, to.on) = (3, window, focused as u32),
            Notice::PointerMove { window, x, y } => (to.kind, to.window, to.x, to.y) = (4, window, x, y),
            Notice::PointerLeave { window } => (to.kind, to.window) = (5, window),
            Notice::Button { window, button, pressed, x, y } => {
                (to.kind, to.window, to.number, to.on, to.x, to.y) = (6, window, button, pressed as u32, x, y);
            }
            Notice::Wheel { window, x, y } => (to.kind, to.window, to.x, to.y) = (7, window, x, y),
            Notice::Key { window, scan, key, pressed } => {
                (to.kind, to.window, to.scan, to.number, to.on) = (8, window, scan, key, pressed as u32);
            }
            Notice::Configure { window, rect, show, edges, count } => {
                (to.kind, to.window, to.rect, to.edges, to.number) = (9, window, rect.into(), edges, count);
                to.on = (show == Show::Maximized) as u32;
            }
            Notice::Dragged { window, began } => (to.kind, to.window, to.on) = (10, window, began as u32),
            Notice::Minimize { window, minimized } => (to.kind, to.window, to.on) = (11, window, minimized as u32),
            Notice::Close { window } => (to.kind, to.window) = (12, window),
            Notice::Cancel { window } => (to.kind, to.window) = (13, window),
            Notice::Shown { window } => (to.kind, to.window) = (14, window),
            Notice::Clipboard { formats } => {
                to.kind = 15;
                put(&mut to.text, &formats.join("\n"));
            }
            Notice::Wanted { format } => {
                to.kind = 16;
                put(&mut to.text, &format);
            }
        }
        Some(1)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_window(at: *const c_void, window: u32, state: *const CState) -> c_int {
    unsafe {
        send(at, || {
            let s = state.as_ref()?;
            let state = State {
                owner: s.owner,
                style: s.style,
                ex_style: s.ex_style,
                window: s.window.into(),
                client: s.client.into(),
                frame_top: s.frame_top,
                frame_side: s.frame_side,
                seen: s.seen,
            };
            Some(Request::Window { window, state })
        })
    }
}

#[no_mangle]
unsafe extern "C" fn bw32_destroy(at: *const c_void, window: u32) -> c_int {
    guard(-1, || done(unsafe { shared(at) }?.client.destroy(window)))
}

#[no_mangle]
unsafe extern "C" fn bw32_title(at: *const c_void, window: u32, title: *const c_char) -> c_int {
    unsafe { send(at, || Some(Request::Title { window, text: text(title)? })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_shape(at: *const c_void, window: u32, rects: *const CRect, count: usize) -> c_int {
    let get = || unsafe {
        let rects = (!rects.is_null()).then(|| std::slice::from_raw_parts(rects, count));
        Some(Request::Shape { window, rects: rects.map(|r| r.iter().map(|r| (*r).into()).collect()) })
    };
    unsafe { send(at, get) }
}

#[no_mangle]
unsafe extern "C" fn bw32_layered(at: *const c_void, window: u32, alpha: u8, key: i64, pixels: c_int) -> c_int {
    let layered = Layered { alpha, key: u32::try_from(key).ok(), pixels: pixels != 0 };
    unsafe { send(at, || Some(Request::Layered { window, layered })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_show(
    at: *const c_void,
    window: u32,
    pixels: *const u32,
    width: u32,
    height: u32,
    damage: CRect,
) -> c_int {
    guard(-1, || {
        let count = (width as usize).checked_mul(height as usize)?;
        if pixels.is_null() || count == 0 {
            return None;
        }
        let pixels = unsafe { std::slice::from_raw_parts(pixels, count) };
        let frame = Frame { pixels, width, height };
        Some(unsafe { shared(at) }?.client.show(window, frame, damage.into()).ok()? as c_int)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_stack(at: *const c_void, window: u32, after: u32) -> c_int {
    unsafe { send(at, || Some(Request::Stack { window, after })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_foreground(at: *const c_void, window: u32) -> c_int {
    unsafe { send(at, || Some(Request::Foreground { window })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_drag(at: *const c_void, window: u32, edges: u32) -> c_int {
    let how = if edges == 0 { Drag::Move } else { Drag::Size(edges) };
    unsafe { send(at, || Some(Request::Drag { window, how })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_pointer(at: *const c_void, number: u32) -> c_int {
    let pointer = if number == 0 { Pointer::Nothing } else { Pointer::Standard(number) };
    unsafe { send(at, || Some(Request::Pointer(pointer))) }
}

#[no_mangle]
unsafe extern "C" fn bw32_pointer_image(
    at: *const c_void,
    pixels: *const u32,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
) -> c_int {
    guard(-1, || {
        if pixels.is_null() || !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
            return None;
        }
        let pixels = unsafe { std::slice::from_raw_parts(pixels, (width * height) as usize) };
        done(unsafe { shared(at) }?.client.point_with(pixels, (width, height), (x, y)))
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_mode(at: *const c_void, width: u32, height: u32) -> c_int {
    unsafe { send(at, || Some(Request::Mode { width, height })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_keep_clipboard(at: *const c_void) -> c_int {
    unsafe { send(at, || Some(Request::KeepClipboard)) }
}

#[no_mangle]
unsafe extern "C" fn bw32_copied(at: *const c_void, formats: *const c_char) -> c_int {
    unsafe { send(at, || Some(Request::Copied { formats: text(formats)?.lines().map(String::from).collect() })) }
}

#[no_mangle]
unsafe extern "C" fn bw32_paste(at: *const c_void, format: *const c_char, fd: c_int) -> c_int {
    guard(-1, || {
        // Taken in any case, so that it gets closed.
        let to = unsafe { from_fd(fd) }?;
        done(unsafe { shared(at) }?.client.send_with(&Request::Paste { format: unsafe { text(format) }? }, &[&to]))
    })
}

// The keyboard.

#[no_mangle]
unsafe extern "C" fn bw32_type(
    at: *const c_void,
    key: u32,
    held: u32,
    keep: c_int,
    to: *mut u16,
    size: c_int,
) -> c_int {
    const UNKNOWN: c_int = -2;
    guard(UNKNOWN, || {
        let keys = &mut *unsafe { shared(at) }?.keys.lock().ok()?;
        let has = |bit: u32| held & bit != 0;
        let held = Held { shift: has(1), ctrl: has(2), alt: has(4), caps: has(8) };
        let mut accent = keys.1;
        let typed = keys.0.type_key(key, held, &mut accent);
        if keep == 0 {
            keys.1 = accent;
        }
        let put = |text: &str| {
            let units: Vec<u16> = text.encode_utf16().take(size.max(0) as usize).collect();
            unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), to, units.len()) };
            units.len() as c_int
        };
        Some(match typed {
            Typed::Text(t) => put(&t),
            Typed::Dead(c) => {
                put(c.encode_utf8(&mut [0; 4]));
                -1
            }
            Typed::Nothing => 0,
            Typed::Unknown => UNKNOWN,
        })
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_key_info(at: *const c_void, by_scan: c_int, number: u32, to: *mut u32) -> c_int {
    guard(0, || {
        let keys = &unsafe { shared(at) }?.keys.lock().ok()?.0;
        let k = if by_scan != 0 { keys.by_scan(number) } else { keys.by_key(number) }?;
        let types = k.types[0];
        let c = char::from_u32(types & !DEAD).filter(|_| types != 0).map_or(0, |c| {
            let mut upper = c.to_uppercase();
            upper.next().filter(|_| upper.next().is_none()).unwrap_or(c) as u32
        });
        let info = [k.scan, k.key, c, (types & DEAD != 0) as u32];
        unsafe { std::ptr::copy_nonoverlapping(info.as_ptr(), to, info.len()) };
        Some(1)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_key_for(at: *const c_void, c: u32) -> c_int {
    guard(-1, || {
        let (key, mods) = unsafe { shared(at) }?.keys.lock().ok()?.0.for_char(char::from_u32(c)?)?;
        Some((mods << 8 | key) as c_int)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_an_error() {
        let none = std::ptr::null();
        unsafe {
            assert!(bw32_connect(none, 0, none).is_null());
            assert_eq!((bw32_mode(none.cast(), 1, 1), bw32_session(none.cast())), (-1, 0));
            assert_eq!(bw32_next(none.cast(), std::ptr::null_mut(), 0), -1);
            assert_eq!(bw32_type(none.cast(), 65, 0, 0, std::ptr::null_mut(), 0), -2);
        }
    }

    /// The header says the same as this file.
    #[test]
    fn sizes() {
        assert_eq!((size_of::<CState>(), size_of::<CNotice>()), (56, 60 + 4096));
    }
}
