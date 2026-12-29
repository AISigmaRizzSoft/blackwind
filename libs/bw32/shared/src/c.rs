// SPDX-License-Identifier: MIT
//! For programs in C, as declared in `include/bw32.h`, which must say the same as this.
//!
//! No compiler checks what comes in here, so this does before using it. What makes no sense changes nothing and is
//! printed, once for each function. Nothing panics into C.
use crate::client::Client;
use crate::keyboard::{for_char, type_key};
use bwos::unix::{from_fd, into_fd, is_open};
use interface::keyboard::DEAD;
use interface::{
    Drag, Frame, Held, Keys, Layered, Notice, Pointer, Rect, Request, Show, State, Typed, MAX_ICON, MAX_OTHERS,
    MAX_RECTS,
};
use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

/// `BW32_VERSION`
const VERSION: u32 = 2;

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
    size: u32,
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
struct CMonitor {
    area: CRect,
    work: CRect,
}

#[repr(C)]
struct CNotice {
    size: u32,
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
    others: [CMonitor; MAX_OTHERS],
}

struct Shared {
    client: Client,
    /// The last [`Notice::Keyboard`], and an accent that waits for a letter.
    keys: Mutex<(Keys, Option<char>)>,
}

/// What was wrong, or nothing if the layer is just gone or has nothing.
type Checked<T> = Result<T, Option<String>>;

fn refuse<T>(why: impl Into<String>) -> Checked<T> {
    Err(Some(why.into()))
}

fn run<T>(name: &'static str, fail: T, f: impl FnOnce() -> Checked<T>) -> T {
    static SAID: Mutex<BTreeSet<&str>> = Mutex::new(BTreeSet::new());
    let result = catch_unwind(AssertUnwindSafe(f)).unwrap_or(Err(Some("something is wrong in the library".into())));
    result.unwrap_or_else(|why| {
        if let Some(why) = why {
            if SAID.lock().is_ok_and(|mut s| s.insert(name)) {
                eprintln!("libbw32: {name}: {why}");
            }
        }
        fail
    })
}

/// # Safety
/// Null and those that aren't aligned are refused, but others have to point to this many.
unsafe fn list<'a, T>(from: *const T, count: usize) -> Checked<&'a [T]> {
    match (from.is_null(), from.is_aligned()) {
        (true, _) => refuse("a pointer is NULL"),
        (_, false) => refuse("a pointer doesn't point to the start of something"),
        _ => Ok(unsafe { std::slice::from_raw_parts(from, count) }),
    }
}

/// The same for something to write to.
unsafe fn list_mut<'a, T>(to: *mut T, count: usize) -> Checked<&'a mut [T]> {
    unsafe { list(to, 0) }?;
    Ok(unsafe { std::slice::from_raw_parts_mut(to, count) })
}

/// The first field of both structs that have one.
unsafe fn sized<T>(at: *const T) -> Checked<()> {
    let said = unsafe { list(at.cast::<u32>(), 1) }?[0] as usize;
    if said != size_of::<T>() {
        return refuse(format!("the size in a struct is {said}, and not {}", size_of::<T>()));
    }
    Ok(())
}

/// # Safety
/// Null, or a text with an end.
unsafe fn text(from: *const c_char) -> Checked<String> {
    unsafe { list(from, 0) }?;
    match unsafe { CStr::from_ptr(from) }.to_str() {
        Ok(t) => Ok(t.into()),
        Err(e) => refuse(format!("a text isn't UTF-8 after {} bytes", e.valid_up_to())),
    }
}

/// All connections, which stay for as long as the program.
static ALL: RwLock<Vec<&'static Shared>> = RwLock::new(vec![]);

/// Only compares the pointer, so it can be anything.
fn shared(at: *const c_void) -> Checked<&'static Shared> {
    let all = ALL.read().unwrap_or_else(|e| e.into_inner());
    let found = all.iter().find(|s| std::ptr::eq(at, (**s as *const Shared).cast()));
    found.copied().ok_or_else(|| Some("that is no connection from bw32_connect".into()))
}

/// The layer being gone is nothing that the program did wrong.
fn done(r: std::io::Result<()>) -> Checked<c_int> {
    r.map(|_| 0).map_err(|_| None)
}

fn send(name: &'static str, at: *const c_void, request: impl FnOnce() -> Checked<Request>) -> c_int {
    run(name, -1, || done(shared(at)?.client.send(&request()?)))
}

/// # Safety
/// See the header for this and all that follow.
#[no_mangle]
unsafe extern "C" fn bw32_connect(
    version: u32,
    display: *const c_char,
    session: u64,
    name: *const c_char,
) -> *const c_void {
    run("bw32_connect", std::ptr::null(), || {
        if version != VERSION {
            return refuse(format!("libbw32.so has ABI version {VERSION}, but {version} is needed"));
        }
        let (display, name) = unsafe { (text(display)?, text(name)?) };
        let client = Client::connect(&display, session, &name).map_err(|_| None)?;
        let new: &Shared = Box::leak(Box::new(Shared { client, keys: Default::default() }));
        ALL.write().unwrap_or_else(|e| e.into_inner()).push(new);
        Ok((new as *const Shared).cast())
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_session(at: *const c_void) -> u64 {
    run("bw32_session", 0, || Ok(shared(at)?.client.session))
}

#[no_mangle]
unsafe extern "C" fn bw32_fd(at: *const c_void) -> c_int {
    run("bw32_fd", -1, || Ok(shared(at)?.client.fd()))
}

#[no_mangle]
unsafe extern "C" fn bw32_next(at: *const c_void, to: *mut CNotice, time: c_int) -> c_int {
    run("bw32_next", -1, || {
        let s = shared(at)?;
        unsafe { sized(to) }?;
        let to = &mut unsafe { list_mut(to, 1) }?[0];
        let time = u64::try_from(time).ok().map(Duration::from_millis);
        let Some((notice, handle)) = s.client.next(time).map_err(|_| None)? else { return Ok(0) };
        // All zeros is fine for it.
        *to = unsafe { std::mem::zeroed() };
        to.size = size_of::<CNotice>() as u32;
        to.fd = handle.map_or(-1, into_fd);
        let put = |to: &mut [c_char], text: &str| {
            let n = text.len().min(to.len() - 1);
            to.iter_mut().zip(&text.as_bytes()[..n]).for_each(|(t, b)| *t = *b as c_char);
        };
        match notice {
            Notice::Welcome { .. } => {}
            Notice::Screen { width, height, real, work, others } => {
                to.number = others.len() as u32;
                for (to, m) in to.others.iter_mut().zip(others) {
                    *to = CMonitor { area: m.area.into(), work: m.work.into() };
                }
                (to.kind, to.x, to.y, to.rect) = (1, width as i32, height as i32, work.into());
                (to.real_width, to.real_height) = real;
            }
            Notice::Keyboard(keys) => {
                to.kind = 2;
                lock(s).0 = keys;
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
        Ok(1)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_window(at: *const c_void, window: u32, state: *const CState) -> c_int {
    {
        send("bw32_window", at, || {
            unsafe { sized(state) }?;
            let s = &unsafe { list(state, 1) }?[0];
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
            Ok(Request::Window { window, state })
        })
    }
}

#[no_mangle]
unsafe extern "C" fn bw32_destroy(at: *const c_void, window: u32) -> c_int {
    run("bw32_destroy", -1, || done(shared(at)?.client.destroy(window)))
}

#[no_mangle]
unsafe extern "C" fn bw32_title(at: *const c_void, window: u32, title: *const c_char) -> c_int {
    send("bw32_title", at, || Ok(Request::Title { window, text: unsafe { text(title) }? }))
}

#[no_mangle]
unsafe extern "C" fn bw32_shape(at: *const c_void, window: u32, rects: *const CRect, count: usize) -> c_int {
    // Those that are too many are cut off anyway.
    let get = || match rects.is_null() {
        true => Ok(None),
        false => unsafe { list(rects, count.min(MAX_RECTS)) }.map(|r| Some(r.iter().map(|r| (*r).into()).collect())),
    };
    send("bw32_shape", at, || Ok(Request::Shape { window, rects: get()? }))
}

#[no_mangle]
unsafe extern "C" fn bw32_layered(at: *const c_void, window: u32, alpha: u8, key: i64, pixels: c_int) -> c_int {
    let layered = Layered { alpha, key: u32::try_from(key).ok(), pixels: pixels != 0 };
    send("bw32_layered", at, || Ok(Request::Layered { window, layered }))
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
    run("bw32_show", -1, || {
        // Four bytes each, which has to fit in the memory of a 32-bit program.
        let count = (width as usize).checked_mul(height as usize).filter(|c| (1..=1 << 28).contains(c));
        let count = count.ok_or_else(|| Some(format!("{width} x {height} is no size for a window")))?;
        let frame = Frame { pixels: unsafe { list(pixels, count) }?, width, height };
        shared(at)?.client.show(window, frame, damage.into()).map(|shown| shown as c_int).map_err(|_| None)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_stack(at: *const c_void, window: u32, after: u32) -> c_int {
    send("bw32_stack", at, || Ok(Request::Stack { window, after }))
}

#[no_mangle]
unsafe extern "C" fn bw32_foreground(at: *const c_void, window: u32) -> c_int {
    send("bw32_foreground", at, || Ok(Request::Foreground { window }))
}

#[no_mangle]
unsafe extern "C" fn bw32_drag(at: *const c_void, window: u32, edges: u32) -> c_int {
    let how = if edges == 0 { Drag::Move } else { Drag::Size(edges) };
    send("bw32_drag", at, || Ok(Request::Drag { window, how }))
}

#[no_mangle]
unsafe extern "C" fn bw32_pointer(at: *const c_void, number: u32) -> c_int {
    let pointer = if number == 0 { Pointer::Nothing } else { Pointer::Standard(number) };
    send("bw32_pointer", at, || Ok(Request::Pointer(pointer)))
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
    run("bw32_pointer_image", -1, || {
        if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
            return refuse(format!("{width} x {height} is no size for a pointer"));
        }
        let pixels = unsafe { list(pixels, (width * height) as usize) }?;
        done(shared(at)?.client.point_with(pixels, (width, height), (x, y)))
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_icon(at: *const c_void, window: u32, pixels: *const u32, width: u32, height: u32) -> c_int {
    run("bw32_icon", -1, || {
        let (size, pixels) = match pixels.is_null() {
            true => ((0, 0), &[][..]),
            false if (1..=MAX_ICON).contains(&width) && (1..=MAX_ICON).contains(&height) => {
                ((width, height), unsafe { list(pixels, (width * height) as usize) }?)
            }
            false => return refuse(format!("{width} x {height} is no size for an icon")),
        };
        shared(at)?.client.icon(window, pixels, size).map(|known| known as c_int).map_err(|_| None)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_mode(at: *const c_void, width: u32, height: u32) -> c_int {
    send("bw32_mode", at, || Ok(Request::Mode { width, height }))
}

#[no_mangle]
unsafe extern "C" fn bw32_keep_clipboard(at: *const c_void) -> c_int {
    send("bw32_keep_clipboard", at, || Ok(Request::KeepClipboard))
}

#[no_mangle]
unsafe extern "C" fn bw32_copied(at: *const c_void, formats: *const c_char) -> c_int {
    send("bw32_copied", at, || {
        Ok(Request::Copied { formats: unsafe { text(formats) }?.lines().map(String::from).collect() })
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_paste(at: *const c_void, format: *const c_char, fd: c_int) -> c_int {
    run("bw32_paste", -1, || {
        // Taken in any case, so that it gets closed.
        let to = is_open(fd).then(|| unsafe { from_fd(fd) }).flatten();
        let to = to.ok_or_else(|| Some(format!("{fd} is no open file")))?;
        done(shared(at)?.client.send_with(&Request::Paste { format: unsafe { text(format) }? }, &[&to]))
    })
}

// The keyboard.

fn lock(s: &Shared) -> std::sync::MutexGuard<'_, (Keys, Option<char>)> {
    s.keys.lock().unwrap_or_else(|e| e.into_inner())
}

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
    run("bw32_type", UNKNOWN, || {
        let keys = &mut *lock(shared(at)?);
        let to = if size > 0 { unsafe { list_mut(to, size as usize) }? } else { &mut [] };
        let has = |bit: u32| held & bit != 0;
        let held = Held { shift: has(1), ctrl: has(2), alt: has(4), caps: has(8) };
        let mut accent = keys.1;
        let typed = type_key(&keys.0, key, held, &mut accent);
        if keep == 0 {
            keys.1 = accent;
        }
        let mut put = |text: &str| {
            let n = text.encode_utf16().count().min(to.len());
            to.iter_mut().zip(text.encode_utf16()).for_each(|(t, unit)| *t = unit);
            n as c_int
        };
        Ok(match typed {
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
    run("bw32_key_info", 0, || {
        let to = unsafe { list_mut(to, 4) }?;
        let keys = &lock(shared(at)?).0;
        let k = if by_scan != 0 { keys.by_scan(number) } else { keys.by_key(number) }.ok_or(None)?;
        let types = k.types[0];
        let c = char::from_u32(types & !DEAD).filter(|_| types != 0).map_or(0, |c| {
            let mut upper = c.to_uppercase();
            upper.next().filter(|_| upper.next().is_none()).unwrap_or(c) as u32
        });
        to.copy_from_slice(&[k.scan, k.key, c, (types & DEAD != 0) as u32]);
        Ok(1)
    })
}

#[no_mangle]
unsafe extern "C" fn bw32_key_for(at: *const c_void, c: u32) -> c_int {
    run("bw32_key_for", -1, || {
        let (key, mods) = for_char(&lock(shared(at)?).0, c).ok_or(None)?;
        Ok((mods << 8 | key) as c_int)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};

    /// The header says the same as this file.
    #[test]
    fn sizes() {
        assert_eq!((size_of::<CState>(), size_of::<CNotice>()), (60, 64 + 4096 + 15 * 32));
    }

    #[test]
    fn nonsense_is_refused() {
        let nowhere = 0x1234 as *const c_void;
        unsafe {
            assert!(bw32_connect(VERSION, null(), 0, null()).is_null());
            assert!(bw32_connect(VERSION + 1, c"x".as_ptr(), 0, c"x".as_ptr()).is_null());
            for at in [null(), nowhere] {
                assert_eq!((bw32_mode(at, 1, 1), bw32_session(at), bw32_fd(at)), (-1, 0, -1));
                assert_eq!((bw32_next(at, null_mut(), 0), bw32_key_for(at, 65)), (-1, -1));
                assert_eq!((bw32_type(at, 65, 0, 0, null_mut(), 9), bw32_paste(at, null(), 12345)), (-2, -1));
            }
        }
        let refused = |r: Checked<()>| matches!(r, Err(Some(_)));
        unsafe {
            let mut state: CState = std::mem::zeroed();
            assert!(refused(sized(&state)) && refused(sized(null::<CState>())));
            assert!(refused(sized((&raw const state).byte_add(1))));
            state.size = 60;
            assert!(sized(&state).is_ok());
            assert!(refused(text(c"\xff".as_ptr()).map(|_| ())) && text(c"ok".as_ptr()).is_ok());
        }
    }
}
