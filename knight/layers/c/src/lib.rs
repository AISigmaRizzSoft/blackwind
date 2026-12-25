// SPDX-License-Identifier: MIT
//! `libknight.so`: the engine and windows for toolkits in C and C++ that stand
//! in for others. See `knight.h`, which must be the same as this.
//!
//! Almost everything here is unsafe because C can pass anything. What it does
//! with that stays in this file. Nothing panics into C.
mod window;

use bw_app::settings::Settings;
use bwos::unix::{fd_of, into_fd};
use engine::{
    Action, Cut, Drawing, Fonts, Id, Image, Key, Lines, Modifiers, Origin, Rect, Span, States, Ui, Underline,
};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::os::fd::IntoRawFd;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use window::{Dragged, Event, Place, Windows};

const VERSION: c_int = 1;

struct Library {
    ui: Ui,
    windows: Windows,
    settings: Settings,
    pixels: Vec<u32>,
    /// What [`kn_paint`] returned last.
    picture: Option<Image>,
    copied: CString,
    /// What [`kn_text`] returned last.
    text: CString,
}

thread_local! {
    static LIBRARY: RefCell<Option<Library>> = const { RefCell::new(None) };
}

fn with<T>(fail: T, f: impl FnOnce(&mut Library) -> Option<T>) -> T {
    let run = || LIBRARY.with(|l| f(l.try_borrow_mut().ok()?.as_mut()?));
    catch_unwind(AssertUnwindSafe(run)).ok().flatten().unwrap_or(fail)
}

fn windows(f: impl FnOnce(&mut Windows)) {
    with((), |l| {
        f(&mut l.windows);
        Some(())
    })
}

/// Do something with a widget, if there is one.
fn on<T>(node: u64, fail: T, f: impl FnOnce(&mut Library, Id) -> T) -> T {
    with(None, |l| {
        let id = Id::from_number(node).filter(|id| l.ui.exists(*id))?;
        Some(Some(f(l, id)))
    })
    .unwrap_or(fail)
}

/// # Safety
/// Null, or a text with an end.
unsafe fn text(from: *const c_char) -> String {
    if from.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned()
}

/// # Safety
/// So many of them have to be there.
unsafe fn list<'a, T>(from: *const T, count: c_int) -> &'a [T] {
    if from.is_null() || count <= 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(from, count as usize) }
}

/// # Safety
/// Null, or room for one.
unsafe fn put<T>(to: *mut T, value: T) {
    if !to.is_null() {
        unsafe { to.write(value) }
    }
}

fn c_text(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn copy_text(to: &mut [c_char], text: &str) {
    let mut n = text.len().min(to.len() - 1);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    to.fill(0);
    to.iter_mut().zip(&text.as_bytes()[..n]).for_each(|(t, b)| *t = *b as c_char);
}

fn open(app: &str) -> std::io::Result<Library> {
    let fonts = match std::env::var_os("KNIGHT_FONTS") {
        Some(folder) => Fonts::in_folder(Path::new(&folder)),
        None => Fonts::installed(),
    };
    let mut ui = Ui::new(fonts.ok_or_else(|| std::io::Error::other("there are no fonts"))?, app);
    // As other toolkits have it.
    ui.use_font_lines();
    let settings = Settings::load();
    ui.set_css(Origin::App, &settings.css());
    ui.set_css(Origin::Theme, &settings.theme_css());
    let windows = Windows::open(app)?;
    Ok(Library {
        ui,
        windows,
        settings,
        pixels: vec![],
        picture: None,
        copied: CString::default(),
        text: CString::default(),
    })
}

/// # Safety
/// See the header for this and all that follow.
#[no_mangle]
unsafe extern "C" fn kn_open(version: c_int, app: *const c_char) -> c_int {
    if version != VERSION {
        eprintln!("libknight: this is version {VERSION}, but the toolkit wants {version}");
        return -1;
    }
    let app = unsafe { text(app) };
    let run = || {
        LIBRARY.with(|l| {
            let mut l = l.borrow_mut();
            if l.is_none() {
                *l = Some(open(&app)?);
            }
            Ok::<_, std::io::Error>(())
        })
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            eprintln!("libknight: {e}");
            -1
        }
        Err(_) => -1,
    }
}

// Widgets.

#[no_mangle]
unsafe extern "C" fn kn_node(kind: c_int, name: *const c_char) -> u64 {
    let name = unsafe { text(name) };
    with(0, |l| {
        let id = match kind {
            0 => l.ui.plain(&name),
            1 => {
                let id = l.ui.text("");
                l.ui.set_lines(id, Lines::default());
                id
            }
            2 => l.ui.entry("", ""),
            _ => return None,
        };
        l.ui.set_name(id, &name);
        Some(id.number())
    })
}

#[no_mangle]
extern "C" fn kn_free(node: u64) {
    on(node, (), |l, id| l.ui.remove(id))
}

#[no_mangle]
extern "C" fn kn_insert(parent: u64, child: u64, at: c_int) {
    on(parent, (), |l, p| {
        let Some(c) = Id::from_number(child).filter(|c| l.ui.exists(*c)) else { return };
        // Not into itself.
        if l.ui.top(p) == c {
            return;
        }
        l.ui.detach(c);
        l.ui.add_at(p, c, usize::try_from(at).unwrap_or(usize::MAX));
    })
}

#[no_mangle]
extern "C" fn kn_detach(node: u64) {
    on(node, (), |l, id| l.ui.detach(id))
}

#[no_mangle]
unsafe extern "C" fn kn_set_name(node: u64, name: *const c_char) {
    let name = unsafe { text(name) };
    on(node, (), |l, id| l.ui.set_name(id, &name))
}

#[no_mangle]
unsafe extern "C" fn kn_set_id(node: u64, name: *const c_char) {
    let name = unsafe { text(name) };
    on(node, (), |l, id| l.ui.set_css_id(id, &name))
}

#[no_mangle]
unsafe extern "C" fn kn_set_class(node: u64, name: *const c_char, set: c_int) {
    let name = unsafe { text(name) };
    on(node, (), |l, id| l.ui.set_class(id, &name, set != 0))
}

#[no_mangle]
extern "C" fn kn_set_states(node: u64, states: c_uint) {
    on(node, (), |l, id| l.ui.set_states(id, States(states as u16)))
}

#[no_mangle]
extern "C" fn kn_set_visible(node: u64, visible: c_int) {
    on(node, (), |l, id| l.ui.set_visible(id, visible != 0))
}

#[no_mangle]
extern "C" fn kn_set_elsewhere(node: u64, on_: c_int) {
    on(node, (), |l, id| l.ui.set_elsewhere(id, on_ != 0))
}

#[no_mangle]
unsafe extern "C" fn kn_paint(node: u64, scale: f64, to: *mut CPicture) {
    let found = on(node, CPicture::NONE, |l, id| {
        let Some(d) = l.ui.picture(id, scale.clamp(0.01, 16.0) as f32) else { return CPicture::NONE };
        let (width, height) = (d.image.width() as c_int, d.image.height() as c_int);
        let image = l.picture.insert(d.image);
        CPicture { x: d.x as c_int, y: d.y as c_int, width, height, pixels: image.pixels().as_ptr() }
    });
    unsafe { *to = found };
}

#[no_mangle]
extern "C" fn kn_set_opacity(node: u64, opacity: f64) {
    on(node, (), |l, id| l.ui.set_opacity(id, opacity as f32))
}

#[no_mangle]
extern "C" fn kn_set_clip(node: u64, clip: c_int) {
    on(node, (), |l, id| l.ui.set_clip(id, clip != 0))
}

#[no_mangle]
extern "C" fn kn_put(node: u64, x: f64, y: f64, w: f64, h: f64) {
    let at = Rect { x: x as f32, y: y as f32, w: w.max(0.0) as f32, h: h.max(0.0) as f32 };
    on(node, (), |l, id| l.ui.put(id, at))
}

type Skip = unsafe extern "C" fn(u64, *mut c_void) -> c_int;

#[no_mangle]
unsafe extern "C" fn kn_at(top: u64, x: f64, y: f64, skip: Option<Skip>, data: *mut c_void) -> u64 {
    let skip = |id: Id| skip.is_some_and(|f| unsafe { f(id.number(), data) } != 0);
    on(top, 0, |l, id| {
        l.ui.settle(id);
        l.ui.at(id, x as f32, y as f32, &skip).map_or(0, Id::number)
    })
}

// Styles.

#[repr(C)]
struct CStyle {
    margin: [f32; 4],
    border: [f32; 4],
    padding: [f32; 4],
    min_width: f32,
    min_height: f32,
    gap: [f32; 2],
    icon_size: f32,
    icon_style: c_int,
    font_size: f32,
    line_height: f32,
    opacity: f32,
    color: u32,
    background: u32,
    weight: c_int,
    italic: c_int,
    font: [c_char; 64],
}

#[no_mangle]
unsafe extern "C" fn kn_style(node: u64, to: *mut CStyle) {
    let Some(to) = (unsafe { to.as_mut() }) else { return };
    // All zeros is fine for it.
    *to = unsafe { std::mem::zeroed() };
    on(node, (), |l, id| {
        let s = l.ui.style(id);
        (to.margin, to.border, to.padding) = (s.margin.0, s.border.0, s.padding.0);
        (to.min_width, to.min_height) = (s.min_width, s.min_height);
        (to.gap, to.icon_size) = (s.gap, s.icon_size);
        to.icon_style = s.icon_symbolic.map_or(0, |on| if on { 1 } else { 2 });
        (to.font_size, to.line_height, to.opacity) = (s.font_size, s.line_height, s.opacity);
        (to.color, to.background) = (color(s.color), color(s.background));
        (to.weight, to.italic) = (s.font_weight as c_int, s.italic as c_int);
        copy_text(&mut to.font, s.font_family.first().map_or("", |f| f));
    })
}

fn color(c: engine::style::Color) -> u32 {
    let [r, g, b, a] = c.0.map(|v| (v * 255.0).round() as u32);
    a << 24 | r << 16 | g << 8 | b
}

type Say = unsafe extern "C" fn(c_int, *const c_char, *mut c_void);

#[no_mangle]
unsafe extern "C" fn kn_set_css(level: c_int, css: *const c_char, say: Option<Say>, data: *mut c_void) {
    let css = unsafe { text(css) };
    let (before, problems) = with((0, vec![]), |l| {
        if level > 0 {
            return Some((0, l.ui.set_css(Origin::Extra(level as u16), &css)));
        }
        let own = l.settings.css();
        Some((own.lines().count() as c_int, l.ui.set_css(Origin::App, &(own + &css))))
    });
    // Not while something is borrowed, since this may call us.
    for p in say.iter().flat_map(|_| &problems) {
        let text = c_text(&p.text);
        say.inspect(|say| unsafe { say(p.line as c_int - before, text.as_ptr(), data) });
    }
}

#[no_mangle]
unsafe extern "C" fn kn_color(name: *const c_char, to: *mut u32) -> c_int {
    let name = unsafe { text(name) };
    let Some(found) = with(None, |l| Some(l.ui.named_color(&name))) else { return 0 };
    unsafe { *to = color(found) };
    1
}

#[no_mangle]
extern "C" fn kn_is_dark() -> c_int {
    with(1, |l| Some(l.settings.dark as c_int))
}

// Pictures.

#[repr(C)]
struct CPicture {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    pixels: *const u32,
}

impl CPicture {
    const NONE: CPicture = CPicture { x: 0, y: 0, width: 0, height: 0, pixels: std::ptr::null() };

    unsafe fn copy(&self) -> Option<Image> {
        let count = self.width.max(0).checked_mul(self.height.max(0))?;
        let pixels = unsafe { list(self.pixels, count) }.to_vec();
        Image::new(self.width.max(0) as usize, self.height.max(0) as usize, pixels)
    }
}

type Find = unsafe extern "C" fn(*const c_char, *mut CPicture, *mut c_void) -> c_int;

#[no_mangle]
extern "C" fn kn_set_picture_source(find: Option<Find>, data: *mut c_void) {
    let Some(find) = find else { return };
    with((), |l| {
        l.ui.set_picture_source(move |url| {
            let (url, mut to) = (c_text(url), CPicture::NONE);
            let found = unsafe { find(url.as_ptr(), &mut to, data) } != 0;
            found.then(|| unsafe { to.copy() })?
        });
        Some(())
    })
}

#[no_mangle]
unsafe extern "C" fn kn_set_pictures(node: u64, below: *const CPicture, nb: c_int, above: *const CPicture, na: c_int) {
    let read = |p: &CPicture| Some(Drawing { image: unsafe { p.copy() }?, x: p.x as f32, y: p.y as f32 });
    let below = unsafe { list(below, nb) }.iter().filter_map(read).collect();
    let above = unsafe { list(above, na) }.iter().filter_map(read).collect();
    on(node, (), |l, id| l.ui.set_drawings(id, below, above))
}

// Text.

#[repr(C)]
struct CLines {
    wrap: c_int,
    anywhere: c_int,
    cut: c_int,
    most: c_int,
    x: f32,
    y: f32,
    justify: f32,
}

#[repr(C)]
struct CSpan {
    start: c_int,
    end: c_int,
    weight: c_int,
    italic: c_int,
    underline: c_int,
    strike: c_int,
    overline: c_int,
    scale: f32,
    rise: f32,
    spacing: f32,
    high: f32,
    underline_color: u32,
    color: u32,
    background: u32,
    family: *const c_char,
}

#[no_mangle]
unsafe extern "C" fn kn_set_text(node: u64, new: *const c_char) {
    let new = unsafe { text(new) };
    on(node, (), |l, id| l.ui.set_text(id, &new))
}

#[no_mangle]
unsafe extern "C" fn kn_set_lines(node: u64, how: *const CLines) {
    let Some(h) = (unsafe { how.as_ref() }) else { return };
    let cut = match h.cut {
        1 => Cut::Start,
        2 => Cut::Middle,
        3 => Cut::End,
        _ => Cut::Nothing,
    };
    let (wrap, anywhere, most) = (h.wrap != 0, h.anywhere != 0, h.most.max(0) as usize);
    on(node, (), |l, id| l.ui.set_lines(id, Lines { wrap, anywhere, cut, most, at: (h.x, h.y), justify: h.justify }))
}

#[no_mangle]
unsafe extern "C" fn kn_set_spans(node: u64, spans: *const CSpan, count: c_int) {
    let read = |s: &CSpan| Span {
        range: s.start.max(0) as usize..s.end.max(s.start).max(0) as usize,
        weight: u16::try_from(s.weight).ok(),
        italic: (s.italic >= 0).then_some(s.italic > 0),
        family: match s.family.is_null() {
            true => vec![],
            false => unsafe { text(s.family) }.split(',').map(|n| n.trim().to_string()).collect(),
        },
        underline: match s.underline {
            1 => Underline::Single,
            2 => Underline::Double,
            3 => Underline::Low,
            4 => Underline::Wave,
            _ => Underline::No,
        },
        underline_color: (s.underline_color != 0).then_some(s.underline_color),
        strike: s.strike != 0,
        overline: s.overline != 0,
        rise: s.rise,
        spacing: s.spacing,
        high: (s.high > 0.0).then_some(s.high),
        scale: (s.scale > 0.0).then_some(s.scale),
        color: (s.color != 0).then_some(s.color),
        background: (s.background != 0).then_some(s.background),
    };
    let spans = unsafe { list(spans, count) }.iter().map(read).collect();
    on(node, (), |l, id| l.ui.set_spans(id, spans))
}

#[no_mangle]
unsafe extern "C" fn kn_text_widths(node: u64, word: *mut f32, all: *mut f32) {
    let (w, a) = on(node, (0.0, 0.0), |l, id| l.ui.text_widths(id));
    unsafe { (put(word, w), put(all, a)) };
}

#[no_mangle]
unsafe extern "C" fn kn_text_size(node: u64, width: f32, w: *mut f32, h: *mut f32, baseline: *mut f32) {
    let width = (width >= 0.0).then_some(width);
    let (x, y, b) = on(node, (0.0, 0.0, 0.0), |l, id| l.ui.text_size(id, width));
    unsafe { (put(w, x), put(h, y), put(baseline, b)) };
}

#[no_mangle]
unsafe extern "C" fn kn_width_of(node: u64, what: *const c_char) -> f32 {
    let what = unsafe { text(what) };
    on(node, 0.0, |l, id| l.ui.width_of(id, &what))
}

#[no_mangle]
unsafe extern "C" fn kn_line(node: u64, height: *mut f32, baseline: *mut f32) {
    let (h, b) = on(node, (0.0, 0.0), |l, id| l.ui.line_height(id));
    unsafe { (put(height, h), put(baseline, b)) };
}

#[no_mangle]
extern "C" fn kn_text_at(node: u64, x: f64, y: f64) -> c_int {
    on(node, 0, |l, id| {
        l.ui.settle(l.ui.top(id));
        l.ui.text_at(id, x as f32, y as f32) as c_int
    })
}

// Entries.

const LETTER: c_int = 0x100;

const KEYS: [Key; 14] = [
    Key::Tab,
    Key::Enter,
    Key::Escape,
    Key::Space,
    Key::Backspace,
    Key::Delete,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
];

fn key_number(key: Option<Key>) -> c_int {
    match key {
        None => 0,
        Some(Key::Letter(c)) => LETTER + c as c_int,
        Some(k) => KEYS.iter().position(|x| *x == k).map_or(0, |i| i as c_int + 1),
    }
}

fn key_of(number: c_int) -> Option<Key> {
    if number >= LETTER {
        return char::from_u32((number - LETTER) as u32).map(Key::Letter);
    }
    KEYS.get(usize::try_from(number - 1).ok()?).copied()
}

/// What the entry wants, as in the header.
fn wishes(l: &mut Library) -> c_int {
    let mut out = 0;
    for a in l.ui.entry_actions() {
        out |= match a {
            Action::Changed(_) => 1,
            Action::Submitted(_) => 2,
            Action::Copy(t) => {
                l.copied = c_text(&t);
                4
            }
            Action::Paste => 8,
            _ => 0,
        };
    }
    out
}

#[no_mangle]
extern "C" fn kn_focus_entry(node: u64) {
    with((), |l| {
        let id = Id::from_number(node).filter(|id| l.ui.exists(*id));
        l.ui.focus_entry(id);
        Some(())
    })
}

#[no_mangle]
extern "C" fn kn_entry_key(node: u64, key: c_int, modifiers: c_uint) -> c_int {
    let Some(key) = key_of(key) else { return -1 };
    let is = |bit| modifiers & bit != 0;
    let modifiers = Modifiers { shift: is(1), ctrl: is(4), alt: is(8) };
    on(node, -1, |l, id| {
        let used = l.ui.entry_key(id, key, modifiers);
        let wishes = wishes(l);
        if used || wishes != 0 {
            wishes
        } else {
            -1
        }
    })
}

#[no_mangle]
unsafe extern "C" fn kn_entry_type(node: u64, what: *const c_char) -> c_int {
    let what = unsafe { text(what) };
    on(node, 0, |l, id| {
        l.ui.entry_type(id, &what);
        wishes(l)
    })
}

#[no_mangle]
extern "C" fn kn_text(node: u64) -> *const c_char {
    on(node, c"".as_ptr(), |l, id| {
        l.text = c_text(l.ui.text_of(id));
        l.text.as_ptr()
    })
}

#[no_mangle]
extern "C" fn kn_copied() -> *const c_char {
    with(c"".as_ptr(), |l| Some(l.copied.as_ptr()))
}

#[no_mangle]
extern "C" fn kn_entry_at(node: u64, x: f64) -> c_int {
    on(node, 0, |l, id| {
        l.ui.settle(l.ui.top(id));
        l.ui.entry_at(id, x as f32) as c_int
    })
}

#[no_mangle]
extern "C" fn kn_select(node: u64, from: c_int, to: c_int) {
    let end = |i: c_int| usize::try_from(i).unwrap_or(usize::MAX);
    on(node, (), |l, id| l.ui.select(id, end(from), end(to)))
}

#[no_mangle]
unsafe extern "C" fn kn_selection(node: u64, from: *mut c_int, to: *mut c_int) {
    let (f, t) = on(node, (0, 0), |l, id| l.ui.selection(id));
    unsafe { (put(from, f as c_int), put(to, t as c_int)) };
}

#[no_mangle]
unsafe extern "C" fn kn_set_placeholder(node: u64, what: *const c_char) {
    let what = unsafe { text(what) };
    on(node, (), |l, id| l.ui.set_placeholder(id, &what))
}

#[no_mangle]
unsafe extern "C" fn kn_set_hidden(node: u64, with: *const c_char) {
    let with = unsafe { text(with) }.chars().next();
    on(node, (), |l, id| l.ui.set_hidden(id, with))
}

#[no_mangle]
extern "C" fn kn_entry_width(node: u64) -> f32 {
    on(node, 0.0, |l, id| l.ui.entry_width(id))
}

#[no_mangle]
unsafe extern "C" fn kn_caret(node: u64, at: *mut [f32; 4]) {
    let r = on(node, Rect::default(), |l, id| {
        l.ui.settle(l.ui.top(id));
        l.ui.caret(id)
    });
    unsafe { put(at, [r.x, r.y, r.w, r.h]) };
}

// Windows.

#[repr(C)]
struct CPlace {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    anchor: c_int,
    gravity: c_int,
    dx: c_int,
    dy: c_int,
    flip_x: c_int,
    flip_y: c_int,
    grab: c_int,
}

#[no_mangle]
unsafe extern "C" fn kn_window(title: *const c_char) -> c_int {
    let title = unsafe { text(title) };
    with(0, |l| Some(l.windows.window(&title)))
}

impl CPlace {
    fn place(&self) -> Place {
        Place {
            at: (self.x, self.y),
            size: (self.width, self.height),
            anchor: self.anchor,
            gravity: self.gravity,
            offset: (self.dx, self.dy),
            flip: (self.flip_x != 0, self.flip_y != 0),
            grab: self.grab != 0,
        }
    }
}

#[no_mangle]
unsafe extern "C" fn kn_popup(parent: c_int, place: *const CPlace, width: c_int, height: c_int) -> c_int {
    let Some(p) = (unsafe { place.as_ref() }) else { return 0 };
    with(0, |l| l.windows.popup(parent, &p.place(), (width, height)))
}

#[no_mangle]
unsafe extern "C" fn kn_popup_move(window: c_int, place: *const CPlace, width: c_int, height: c_int) -> c_int {
    let Some(p) = (unsafe { place.as_ref() }) else { return 0 };
    with(0, |l| Some(l.windows.move_popup(window, &p.place(), (width, height)) as c_int))
}

#[no_mangle]
extern "C" fn kn_close(window: c_int) {
    windows(|w| w.close(window))
}

#[no_mangle]
unsafe extern "C" fn kn_set_title(window: c_int, title: *const c_char) {
    let title = unsafe { text(title) };
    windows(|w| w.set_title(window, &title))
}

#[no_mangle]
extern "C" fn kn_set_parent(window: c_int, parent: c_int) {
    windows(|w| w.set_parent(window, parent))
}

#[no_mangle]
extern "C" fn kn_set_limits(window: c_int, min_width: c_int, min_height: c_int, max_width: c_int, max_height: c_int) {
    let fit = |w: c_int, h: c_int| (w.max(0), h.max(0));
    windows(|w| w.set_limits(window, fit(min_width, min_height), fit(max_width, max_height)))
}

#[no_mangle]
extern "C" fn kn_set_state(window: c_int, state: c_int, set: c_int) {
    windows(|w| w.set_state(window, state, set != 0))
}

#[no_mangle]
extern "C" fn kn_minimize(window: c_int) {
    windows(|w| w.minimize(window))
}

#[no_mangle]
extern "C" fn kn_start_move(window: c_int) {
    windows(|w| w.start_move(window))
}

#[no_mangle]
extern "C" fn kn_start_resize(window: c_int, sides: c_int) {
    windows(|w| w.start_resize(window, sides))
}

#[no_mangle]
extern "C" fn kn_draw(window: c_int, top: u64, width: c_int, height: c_int) -> c_int {
    // No screen is larger, and the size in bytes has to fit in 31 bits.
    let size = |v: c_int| u32::try_from(v).ok().filter(|v| (1..=16384).contains(v));
    let (Some(w), Some(h)) = (size(width), size(height)) else { return 0 };
    on(top, 0, |l, id| {
        if !l.windows.is_ready(window) {
            return 0;
        }
        l.ui.settle(id);
        l.pixels.clear();
        l.pixels.resize((w * h) as usize, 0);
        l.ui.paint_tree(id, &mut l.pixels, w as usize, 1.0);
        match l.windows.show(window, (w, h), &l.pixels) {
            Ok(()) => 1,
            Err(e) => {
                eprintln!("libknight: can't draw: {e}");
                0
            }
        }
    })
}

#[no_mangle]
extern "C" fn kn_want_frame(window: c_int) {
    windows(|w| w.want_frame(window))
}

#[no_mangle]
unsafe extern "C" fn kn_set_cursor(name: *const c_char) {
    let name = unsafe { text(name) };
    windows(|w| w.set_cursor(&name))
}

// Events.

#[repr(C)]
struct CEvent {
    kind: c_int,
    window: c_int,
    x: f64,
    y: f64,
    time: u32,
    modifiers: c_uint,
    button: c_int,
    down: c_int,
    precise: c_int,
    code: c_int,
    symbol: c_int,
    key: c_int,
    width: c_int,
    height: c_int,
    state: c_int,
    fd: c_int,
    text: [c_char; 128],
}

#[no_mangle]
extern "C" fn kn_fd() -> c_int {
    with(-1, |l| Some(fd_of(&l.windows.watch())))
}

#[no_mangle]
extern "C" fn kn_timeout() -> c_int {
    // Rounded up, or it would wait for nothing a few times.
    with(-1, |l| l.windows.timeout().map(|t| t.as_micros().div_ceil(1000) as c_int))
}

#[no_mangle]
unsafe extern "C" fn kn_next(to: *mut CEvent) -> c_int {
    let Some(to) = (unsafe { to.as_mut() }) else { return 0 };
    // All zeros is fine for it.
    *to = unsafe { std::mem::zeroed() };
    to.fd = -1;
    with(0, |l| {
        let e = l.windows.next()?;
        to.modifiers = l.windows.modifiers();
        match e {
            Event::Pointer { window, at, time } => {
                (to.kind, to.window, (to.x, to.y), to.time) = (1, window, at, time);
            }
            Event::PointerLeft { window } => (to.kind, to.window) = (2, window),
            Event::Button { window, at, time, button, down } => {
                (to.kind, to.window, (to.x, to.y), to.time) = (3, window, at, time);
                (to.button, to.down) = (button, down as c_int);
            }
            Event::Scroll { window, by, time, precise } => {
                (to.kind, to.window, (to.x, to.y), to.time) = (4, window, by, time);
                to.precise = precise as c_int;
            }
            Event::Key { window, time, code, down, modifiers, stroke } => {
                (to.kind, to.window, to.time, to.code) = (5, window, time, code as c_int);
                (to.down, to.modifiers, to.symbol) = (down as c_int, modifiers, stroke.symbol as c_int);
                to.key = key_number(stroke.key);
                copy_text(&mut to.text, &stroke.text);
            }
            Event::Keys { window, here } => (to.kind, to.window, to.down) = (6, window, here as c_int),
            Event::Configure { window, size, state } => {
                (to.kind, to.window, (to.width, to.height), to.state) = (7, window, size, state);
            }
            Event::Placed { window, at, size } => {
                (to.kind, to.window, (to.width, to.height)) = (8, window, size);
                (to.x, to.y) = (at.0 as f64, at.1 as f64);
            }
            Event::Closed { window } => (to.kind, to.window) = (9, window),
            Event::Frame { window } => (to.kind, to.window) = (10, window),
            Event::Clipboard => to.kind = 11,
            Event::Send { format, to: fd, dragged } => {
                (to.kind, to.fd, to.down) = (12, fd.into_raw_fd(), dragged as c_int);
                copy_text(&mut to.text, &format);
            }
            Event::Lost => to.kind = 13,
            Event::Gone => to.kind = 14,
            Event::Over { window, at, time, new } => {
                (to.kind, to.window, (to.x, to.y), to.time) = (15, window, at, time);
                to.down = new as c_int;
            }
            Event::OverLeft { window } => (to.kind, to.window) = (16, window),
            Event::Dropped { window } => (to.kind, to.window) = (17, window),
            Event::Dragged(how) => {
                (to.kind, to.state) = match how {
                    Dragged::Over(action) => (18, action as c_int),
                    Dragged::Dropped => (19, 0),
                    Dragged::Done => (20, 1),
                    Dragged::Cancelled => (20, 0),
                }
            }
        }
        Some(1)
    })
}

#[no_mangle]
extern "C" fn kn_flush() {
    windows(|w| w.flush())
}

// Clipboard.

#[no_mangle]
unsafe extern "C" fn kn_copy(formats: *const *const c_char, count: c_int) {
    let formats: Vec<String> = unsafe { list(formats, count) }.iter().map(|f| unsafe { text(*f) }).collect();
    windows(|w| w.copy(&formats))
}

#[repr(C)]
struct KnScreen {
    place: [c_int; 4],
    real: [c_int; 2],
    rate: c_int,
    scale: c_int,
    name: [c_char; 32],
}

#[no_mangle]
unsafe extern "C" fn kn_screens(out: *mut KnScreen, most: c_int) -> c_int {
    with(0, |l| {
        let all: Vec<_> = l.windows.screens().cloned().collect();
        for (i, s) in all.iter().enumerate().take(if out.is_null() { 0 } else { most.max(0) as usize }) {
            let (w, h) = (s.size.0 / s.scale, s.size.1 / s.scale);
            let mut name = [0; 32];
            copy_text(&mut name, &s.name);
            let (place, real) = ([s.at.0, s.at.1, w, h], [s.real.0, s.real.1]);
            unsafe { out.add(i).write(KnScreen { place, real, rate: s.rate, scale: s.scale, name }) };
        }
        Some(all.len() as c_int)
    })
}

#[no_mangle]
unsafe extern "C" fn kn_formats(buffer: *mut c_char, size: c_int) -> c_int {
    let all = with(String::new(), |l| Some(l.windows.formats().join("\n")));
    if !buffer.is_null() && size > 0 {
        copy_text(unsafe { std::slice::from_raw_parts_mut(buffer, size as usize) }, &all);
    }
    all.len() as c_int
}

#[no_mangle]
unsafe extern "C" fn kn_paste(format: *const c_char) -> c_int {
    let format = unsafe { text(format) };
    with(-1, |l| l.windows.paste(&format).map(into_fd))
}

// Dragging.

#[no_mangle]
extern "C" fn kn_drag_icon(x: c_int, y: c_int) -> c_int {
    with(0, |l| Some(l.windows.icon((x, y))))
}

#[no_mangle]
unsafe extern "C" fn kn_drag(
    from: c_int,
    icon: c_int,
    formats: *const *const c_char,
    count: c_int,
    actions: c_int,
) -> c_int {
    let formats: Vec<String> = unsafe { list(formats, count) }.iter().map(|f| unsafe { text(*f) }).collect();
    with(0, |l| Some(l.windows.drag(from, icon, &formats, actions as u32) as c_int))
}

#[no_mangle]
unsafe extern "C" fn kn_drag_formats(buffer: *mut c_char, size: c_int) -> c_int {
    let all = with(String::new(), |l| Some(l.windows.drag_formats().join("\n")));
    if !buffer.is_null() && size > 0 {
        copy_text(unsafe { std::slice::from_raw_parts_mut(buffer, size as usize) }, &all);
    }
    all.len() as c_int
}

#[no_mangle]
unsafe extern "C" fn kn_drag_answer(format: *const c_char, actions: c_int, best: c_int) {
    let format = (!format.is_null()).then(|| unsafe { text(format) });
    windows(|w| w.drag_answer(format.as_deref(), actions as u32, best as u32))
}

#[no_mangle]
unsafe extern "C" fn kn_drag_read(format: *const c_char) -> c_int {
    let format = unsafe { text(format) };
    with(-1, |l| l.windows.drag_read(&format).map(into_fd))
}

#[no_mangle]
extern "C" fn kn_drag_finish(taken: c_int) {
    windows(|w| w.drag_finish(taken != 0))
}

#[no_mangle]
extern "C" fn kn_set_hotspot(icon: c_int, x: c_int, y: c_int) {
    windows(|w| w.set_hotspot(icon, (x, y)))
}
