// SPDX-License-Identifier: MIT
//! `libknight.so` for toolkits in other languages that stand in for others: plain C functions for the engine, and for
//! windows. See `knight.h`, which must be the same as this.
//!
//! No compiler checks what comes in here, so all of it is checked in this crate before the engine sees it. What makes
//! no sense changes nothing, and [`kn_error`] says what was wrong with it. Panics end here too.
// Most functions of the engine return nothing, and that worked if there was a widget.
#![allow(clippy::unit_arg)]
mod check;

use bw_app::settings::Settings;
use check::*;
use engine::{Action, Id, Image, Key, Modifiers, Origin, Rect, States};
use engine::{Cut, Drawing, Fonts, Lines, Span, Ui, Underline};
use knight_wayland::{Place, Windows};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::path::Path;
use std::sync::OnceLock;
use std::thread::ThreadId;

const VERSION: c_int = 2;

/// The most pixels in a row or column. The size in bytes has to fit in 31 bits.
const MOST: c_int = 16384;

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
/// The thread that opened it
static OWNER: OnceLock<ThreadId> = OnceLock::new();

fn right_thread() -> Checked<()> {
    match OWNER.get() {
        Some(o) if *o != std::thread::current().id() => {
            refuse(THREAD, "the library belongs to the thread that called kn_open")
        }
        _ => Ok(()),
    }
}

fn with<T>(f: impl FnOnce(&mut Library) -> Checked<T>) -> Checked<T> {
    right_thread()?;
    let closed = || Refused(CLOSED, "kn_open has to work first".into());
    let run = |l: &RefCell<Option<Library>>| {
        let mut l = l.try_borrow_mut().map_err(|_| Refused(BUSY, "it can't be used from this callback".into()))?;
        f(l.as_mut().ok_or_else(closed)?)
    };
    LIBRARY.try_with(run).map_err(|_| closed())?
}

/// Do something with a widget.
fn on<T>(node: u64, f: impl FnOnce(&mut Library, Id) -> Checked<T>) -> Checked<T> {
    with(|l| {
        let id = widget(l, node)?;
        f(l, id)
    })
}

fn widget(l: &Library, node: u64) -> Checked<Id> {
    let id = Id::from_number(node).filter(|id| l.ui.exists(*id));
    id.ok_or_else(|| Refused(NODE, format!("there is no widget {node:#x}, or not anymore")))
}

/// The same, if it is a text.
fn label<T>(node: u64, f: impl FnOnce(&mut Library, Id) -> Checked<T>) -> Checked<T> {
    on(node, |l, id| if l.ui.is_label(id) { f(l, id) } else { refuse(KIND, "the widget isn't a KN_TEXT") })
}

fn entry<T>(node: u64, f: impl FnOnce(&mut Library, Id) -> Checked<T>) -> Checked<T> {
    on(node, |l, id| if l.ui.is_entry(id) { f(l, id) } else { refuse(KIND, "the widget isn't a KN_ENTRY") })
}

/// Do something with all windows.
fn windows<T>(f: impl FnOnce(&mut Windows) -> T) -> Checked<T> {
    with(|l| Ok(f(&mut l.windows)))
}

const NORMAL: c_int = 1;
const POPUP: c_int = 2;
const ICON: c_int = 3;

/// A window of one of these kinds
fn window_of(w: &Windows, window: c_int, kinds: &[c_int]) -> Checked<()> {
    match w.kind(window) {
        0 => refuse(WINDOW, format!("there is no window {window}, or not anymore")),
        k if kinds.contains(&k) => Ok(()),
        _ => refuse(KIND, format!("window {window} is of another kind")),
    }
}

/// Do something with a normal window.
fn window<T>(number: c_int, f: impl FnOnce(&mut Windows) -> T) -> Checked<T> {
    with(|l| {
        window_of(&l.windows, number, &[NORMAL])?;
        Ok(f(&mut l.windows))
    })
}

fn open(app: &str) -> Checked<Library> {
    let fonts = match std::env::var_os("KNIGHT_FONTS") {
        Some(folder) => Fonts::in_folder(Path::new(&folder)),
        None => Fonts::installed(),
    };
    let mut ui = Ui::new(fonts.ok_or_else(|| Refused(SYSTEM, "there are no fonts".into()))?, app);
    // As other toolkits have it.
    ui.use_font_lines();
    let settings = Settings::load();
    ui.set_css(Origin::App, &settings.css());
    ui.set_css(Origin::Theme, &settings.theme_css());
    let windows = Windows::open(app).map_err(|e| Refused(SYSTEM, e.to_string()))?;
    let (copied, text) = Default::default();
    Ok(Library { ui, windows, settings, pixels: vec![], picture: None, copied, text })
}

/// Why the last call on this thread failed, or 0.
#[no_mangle]
pub extern "C" fn kn_error() -> c_int {
    last().0
}

#[no_mangle]
pub extern "C" fn kn_error_text() -> *const c_char {
    last().1
}

does! {
    fn kn_open(version: c_int, app: *const c_char) {
        if version != VERSION {
            return refuse(OTHER_VERSION, format!("libknight.so has ABI version {VERSION}, but {version} is needed"));
        }
        let app = unsafe { text(app) }?;
        right_thread()?;
        LIBRARY.with(|l| {
            let mut l = l.try_borrow_mut().map_err(|_| Refused(BUSY, "it is open".into()))?;
            if l.is_none() {
                *l = Some(open(&app)?);
                let _ = OWNER.set(std::thread::current().id());
            }
            Ok(())
        })
    }
}

// Widgets.

gives! {
    fn kn_node(kind: c_int, name: *const c_char) -> u64, or 0 => {
        let name = unsafe { text(name) }?;
        with(|l| {
            let id = match kind {
                0 => l.ui.plain(&name),
                1 => {
                    let id = l.ui.text("");
                    l.ui.set_lines(id, Lines::default());
                    id
                }
                2 => l.ui.entry("", ""),
                _ => return refuse(VALUE, format!("{kind} is no kind of widget")),
            };
            l.ui.set_name(id, &name);
            Ok(id.number())
        })
    }

    fn kn_at(top: u64, x: f64, y: f64, skip: Option<Skip>, data: *mut c_void) -> u64, or 0 => {
        let [x, y] = numbers([x, y])?;
        let skip = |id: Id| skip.is_some_and(|f| unsafe { f(id.number(), data) } != 0);
        on(top, |l, id| {
            l.ui.settle(id);
            Ok(l.ui.at(id, x, y, &skip).map_or(0, Id::number))
        })
    }
}

type Skip = unsafe extern "C" fn(u64, *mut c_void) -> c_int;

does! {
    fn kn_free(node: u64) {
        if node == 0 {
            return Ok(());
        }
        on(node, |l, id| Ok(l.ui.remove(id)))
    }

    fn kn_insert(parent: u64, child: u64, at: c_int) {
        range("the place", at, -1..=c_int::MAX)?;
        on(parent, |l, p| {
            let c = widget(l, child)?;
            let mut above = Some(p);
            while let Some(a) = above {
                if a == c {
                    return refuse(VALUE, "a widget can't be in itself");
                }
                above = l.ui.parent(a);
            }
            l.ui.detach(c);
            l.ui.add_at(p, c, usize::try_from(at).unwrap_or(usize::MAX));
            Ok(())
        })
    }

    fn kn_detach(node: u64) {
        on(node, |l, id| Ok(l.ui.detach(id)))
    }

    fn kn_set_name(node: u64, name: *const c_char) {
        let name = unsafe { text(name) }?;
        on(node, |l, id| Ok(l.ui.set_name(id, &name)))
    }

    fn kn_set_id(node: u64, name: *const c_char) {
        let name = unsafe { text(name) }?;
        on(node, |l, id| Ok(l.ui.set_css_id(id, &name)))
    }

    fn kn_set_class(node: u64, name: *const c_char, set: c_int) {
        let name = unsafe { text(name) }?;
        on(node, |l, id| Ok(l.ui.set_class(id, &name, set != 0)))
    }

    fn kn_set_states(node: u64, states: c_uint) {
        bits("the states", states, 1023)?;
        on(node, |l, id| Ok(l.ui.set_states(id, States(states as u16))))
    }

    fn kn_set_visible(node: u64, visible: c_int) {
        on(node, |l, id| Ok(l.ui.set_visible(id, visible != 0)))
    }

    fn kn_set_elsewhere(node: u64, elsewhere: c_int) {
        on(node, |l, id| Ok(l.ui.set_elsewhere(id, elsewhere != 0)))
    }

    fn kn_paint(node: u64, scale: f64, to: *mut CPicture) {
        let to = unsafe { room(to) }?;
        *to = CPicture::NONE;
        let [scale] = numbers([scale])?;
        if scale <= 0.0 {
            return refuse(VALUE, "the scale has to be more than 0");
        }
        on(node, |l, id| {
            if let Some(d) = l.ui.picture(id, scale.clamp(0.01, 16.0)) {
                let (width, height) = (d.image.width() as c_int, d.image.height() as c_int);
                let image = l.picture.insert(d.image);
                (to.x, to.y, to.width, to.height) = (d.x as c_int, d.y as c_int, width, height);
                to.pixels = image.pixels().as_ptr();
            }
            Ok(())
        })
    }

    fn kn_set_opacity(node: u64, opacity: f64) {
        let [opacity] = numbers([opacity])?;
        on(node, |l, id| Ok(l.ui.set_opacity(id, opacity)))
    }

    fn kn_set_clip(node: u64, clip: c_int) {
        on(node, |l, id| Ok(l.ui.set_clip(id, clip != 0)))
    }

    fn kn_put(node: u64, x: f64, y: f64, w: f64, h: f64) {
        let [x, y, w, h] = numbers([x, y, w, h])?;
        on(node, |l, id| Ok(l.ui.put(id, Rect { x, y, w: w.max(0.0), h: h.max(0.0) })))
    }
}

// Styles.

sized! { "KnStyle"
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
}

does! {
    fn kn_style(node: u64, to: *mut CStyle) {
        let to = unsafe { room(to) }?;
        on(node, |l, id| {
            let s = l.ui.style(id);
            (to.margin, to.border, to.padding) = (s.margin.0, s.border.0, s.padding.0);
            (to.min_width, to.min_height) = (s.min_width, s.min_height);
            (to.gap, to.icon_size) = (s.gap, s.icon_size);
            to.icon_style = s.icon_symbolic.map_or(0, |on| if on { 1 } else { 2 });
            (to.font_size, to.line_height, to.opacity) = (s.font_size, s.line_height, s.opacity);
            (to.color, to.background) = (color(s.color), color(s.background));
            (to.weight, to.italic) = (s.font_weight as c_int, s.italic as c_int);
            copy_text(&mut to.font, s.font_family.first().map_or("", |f| f));
            Ok(())
        })
    }

    fn kn_set_css(level: c_int, css: *const c_char, say: Option<Say>, data: *mut c_void) {
        let css = unsafe { text(css) }?;
        range("the level", level, 0..=u16::MAX as c_int)?;
        let (before, problems) = with(|l| {
            if level > 0 {
                return Ok((0, l.ui.set_css(Origin::Extra(level as u16), &css)));
            }
            let own = l.settings.css();
            Ok((own.lines().count() as c_int, l.ui.set_css(Origin::App, &(own + &css))))
        })?;
        // Not while something is borrowed, since this may call us.
        for p in say.iter().flat_map(|_| &problems) {
            let text = c_text(&p.text);
            say.inspect(|say| unsafe { say(p.line as c_int - before, text.as_ptr(), data) });
        }
        Ok(())
    }
}

fn color(c: engine::style::Color) -> u32 {
    let [r, g, b, a] = c.0.map(|v| (v * 255.0).round() as u32);
    a << 24 | r << 16 | g << 8 | b
}

type Say = unsafe extern "C" fn(c_int, *const c_char, *mut c_void);

gives! {
    fn kn_color(name: *const c_char, to: *mut u32) -> c_int, or 0 => {
        let name = unsafe { text(name) }?;
        let to = unsafe { place(to) }?;
        let found = with(|l| Ok(l.ui.named_color(&name)))?;
        found.into_iter().for_each(|c| *to = color(c));
        Ok(found.is_some() as c_int)
    }

    fn kn_is_dark() -> c_int, or 1 => {
        with(|l| Ok(l.settings.dark as c_int))
    }
}

// Pictures.

sized! { "KnPicture"
struct CPicture {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    pixels: *const u32,
}
}

impl CPicture {
    const NONE: CPicture =
        CPicture { size: size_of::<CPicture>() as u32, x: 0, y: 0, width: 0, height: 0, pixels: std::ptr::null() };

    /// None if it is empty.
    unsafe fn copy(&self) -> Checked<Option<Image>> {
        for v in [self.width, self.height] {
            range("the size of a picture", v, 0..=c_int::MAX)?;
        }
        let Some(count) = self.width.checked_mul(self.height) else {
            return refuse(VALUE, "the picture is too large");
        };
        let pixels = unsafe { list(self.pixels, count) }?.to_vec();
        Ok(Image::new(self.width as usize, self.height as usize, pixels))
    }
}

type Find = unsafe extern "C" fn(*const c_char, *mut CPicture, *mut c_void) -> c_int;

does! {
    fn kn_set_picture_source(find: Option<Find>, data: *mut c_void) {
        let Some(find) = find else { return refuse(NULL, "there is no function") };
        let ask = move |url: &str| {
            let (url, mut to) = (c_text(url), CPicture::NONE);
            let found = unsafe { find(url.as_ptr(), &mut to, data) } != 0;
            // Nobody waits for an answer here.
            let copy = || run("the function of kn_set_picture_source", |_| None, || unsafe { given(&to)?.copy() });
            found.then(copy)?
        };
        with(|l| Ok(l.ui.set_picture_source(ask)))
    }

    fn kn_set_pictures(node: u64, below: *const CPicture, nb: c_int, above: *const CPicture, na: c_int) {
        let read = |p: &CPicture| -> Checked<Option<Drawing>> {
            let image = unsafe { p.copy() }?;
            Ok(image.map(|image| Drawing { image, x: p.x as f32, y: p.y as f32 }))
        };
        let all = |of: *const CPicture, n| -> Checked<Vec<Drawing>> { unsafe { sized_list(of, n) }?.iter().filter_map(|p| read(p).transpose()).collect() };
        let (below, above) = (all(below, nb)?, all(above, na)?);
        on(node, |l, id| Ok(l.ui.set_drawings(id, below, above)))
    }
}

// Text.

sized! { "KnLines"
struct CLines {
    wrap: c_int,
    anywhere: c_int,
    cut: c_int,
    most: c_int,
    x: f32,
    y: f32,
    justify: f32,
}
}

sized! { "KnSpan"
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
}

impl CSpan {
    unsafe fn read(&self) -> Checked<Span> {
        range("the start", self.start, 0..=c_int::MAX)?;
        range("the end", self.end, self.start..=c_int::MAX)?;
        range("the weight", self.weight, -1..=1000)?;
        range("italic", self.italic, -1..=1)?;
        let [rise, spacing, high, scale] = finite([self.rise, self.spacing, self.high, self.scale])?;
        Ok(Span {
            range: self.start as usize..self.end as usize,
            weight: u16::try_from(self.weight).ok(),
            italic: (self.italic >= 0).then_some(self.italic > 0),
            family: match self.family.is_null() {
                true => vec![],
                false => unsafe { text(self.family) }?.split(',').map(|n| n.trim().to_string()).collect(),
            },
            underline: match self.underline {
                0 => Underline::No,
                1 => Underline::Single,
                2 => Underline::Double,
                3 => Underline::Low,
                4 => Underline::Wave,
                n => return refuse(VALUE, format!("{n} is no kind of line")),
            },
            underline_color: (self.underline_color != 0).then_some(self.underline_color),
            strike: self.strike != 0,
            overline: self.overline != 0,
            rise,
            spacing,
            high: (high > 0.0).then_some(high),
            scale: (scale > 0.0).then_some(scale),
            color: (self.color != 0).then_some(self.color),
            background: (self.background != 0).then_some(self.background),
        })
    }
}

does! {
    fn kn_set_text(node: u64, new: *const c_char) {
        let new = unsafe { text(new) }?;
        on(node, |l, id| {
            if !l.ui.is_label(id) && !l.ui.is_entry(id) {
                return refuse(KIND, "the widget has no text");
            }
            Ok(l.ui.set_text(id, &new))
        })
    }

    fn kn_set_lines(node: u64, how: *const CLines) {
        let h = unsafe { given(how) }?;
        let cut = match h.cut {
            0 => Cut::Nothing,
            1 => Cut::Start,
            2 => Cut::Middle,
            3 => Cut::End,
            n => return refuse(VALUE, format!("{n} is no way to cut a text")),
        };
        range("the most lines", h.most, 0..=c_int::MAX)?;
        let [x, y, justify] = finite([h.x, h.y, h.justify])?;
        let (wrap, anywhere, most) = (h.wrap != 0, h.anywhere != 0, h.most as usize);
        label(node, |l, id| Ok(l.ui.set_lines(id, Lines { wrap, anywhere, cut, most, at: (x, y), justify })))
    }

    fn kn_set_spans(node: u64, spans: *const CSpan, count: c_int) {
        let spans = unsafe { sized_list(spans, count) }?;
        let spans = spans.iter().map(|s| unsafe { s.read() }).collect::<Checked<_>>()?;
        label(node, |l, id| Ok(l.ui.set_spans(id, spans)))
    }

    fn kn_text_widths(node: u64, word: *mut f32, all: *mut f32) {
        let (word, all) = unsafe { (word.as_mut(), all.as_mut()) };
        let (w, a) = label(node, |l, id| Ok(l.ui.text_widths(id)))?;
        put(word, w);
        put(all, a);
        Ok(())
    }

    fn kn_text_size(node: u64, width: f32, w: *mut f32, h: *mut f32, baseline: *mut f32) {
        let [width] = finite([width])?;
        let (w, h, baseline) = unsafe { (w.as_mut(), h.as_mut(), baseline.as_mut()) };
        let (x, y, b) = label(node, |l, id| Ok(l.ui.text_size(id, (width >= 0.0).then_some(width))))?;
        put(w, x);
        put(h, y);
        put(baseline, b);
        Ok(())
    }

    fn kn_line(node: u64, height: *mut f32, baseline: *mut f32) {
        let (height, baseline) = unsafe { (height.as_mut(), baseline.as_mut()) };
        let (h, b) = on(node, |l, id| Ok(l.ui.line_height(id)))?;
        put(height, h);
        put(baseline, b);
        Ok(())
    }
}

gives! {
    fn kn_width_of(node: u64, what: *const c_char) -> f32, or 0.0 => {
        let what = unsafe { text(what) }?;
        on(node, |l, id| Ok(l.ui.width_of(id, &what)))
    }

    fn kn_text_at(node: u64, x: f64, y: f64) -> c_int, or 0 => {
        let [x, y] = numbers([x, y])?;
        label(node, |l, id| {
            l.ui.settle(l.ui.top(id));
            Ok(l.ui.text_at(id, x, y) as c_int)
        })
    }
}

// Entries.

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

does! {
    fn kn_focus_entry(node: u64) {
        if node == 0 {
            return with(|l| Ok(l.ui.focus_entry(None)));
        }
        entry(node, |l, id| Ok(l.ui.focus_entry(Some(id))))
    }

    fn kn_select(node: u64, from: c_int, to: c_int) {
        for end in [from, to] {
            range("the place", end, -1..=c_int::MAX)?;
        }
        let end = |i: c_int| usize::try_from(i).unwrap_or(usize::MAX);
        entry(node, |l, id| Ok(l.ui.select(id, end(from), end(to))))
    }

    fn kn_selection(node: u64, from: *mut c_int, to: *mut c_int) {
        let (from, to) = unsafe { (from.as_mut(), to.as_mut()) };
        let (f, t) = entry(node, |l, id| Ok(l.ui.selection(id)))?;
        put(from, f as c_int);
        put(to, t as c_int);
        Ok(())
    }

    fn kn_set_placeholder(node: u64, what: *const c_char) {
        let what = unsafe { text(what) }?;
        entry(node, |l, id| Ok(l.ui.set_placeholder(id, &what)))
    }

    fn kn_set_hidden(node: u64, with: *const c_char) {
        let with = if with.is_null() { None } else { Some(unsafe { text(with) }?) };
        let with = match with.as_deref().map(|t| (t.chars().next(), t.chars().count())) {
            None => None,
            Some((Some(c), 1)) => Some(c),
            _ => return refuse(VALUE, "it has to be one character"),
        };
        entry(node, |l, id| Ok(l.ui.set_hidden(id, with)))
    }

    fn kn_caret(node: u64, at: *mut [f32; 4]) {
        let at = unsafe { place(at) }?;
        let r = entry(node, |l, id| {
            l.ui.settle(l.ui.top(id));
            Ok(l.ui.caret(id))
        })?;
        *at = [r.x, r.y, r.w, r.h];
        Ok(())
    }
}

gives! {
    fn kn_entry_key(node: u64, key: c_int, modifiers: c_uint) -> c_int, or -1 => {
        bits("the modifiers", modifiers, 255)?;
        let key = match u32::try_from(key).ok().map(|k| (k, Key::from_number(k))) {
            Some((0, _)) => None,
            Some((_, Some(key))) => Some(key),
            _ => return refuse(VALUE, format!("{key} is no key")),
        };
        let is = |bit| modifiers & bit != 0;
        let modifiers = Modifiers { shift: is(1), ctrl: is(4), alt: is(8) };
        entry(node, |l, id| {
            let Some(key) = key else { return Ok(-1) };
            let used = l.ui.entry_key(id, key, modifiers);
            let wishes = wishes(l);
            Ok(if used || wishes != 0 { wishes } else { -1 })
        })
    }

    fn kn_entry_type(node: u64, what: *const c_char) -> c_int, or 0 => {
        let what = unsafe { text(what) }?;
        entry(node, |l, id| {
            l.ui.entry_type(id, &what);
            Ok(wishes(l))
        })
    }

    fn kn_text(node: u64) -> *const c_char, or c"".as_ptr() => {
        on(node, |l, id| {
            l.text = c_text(l.ui.text_of(id));
            Ok(l.text.as_ptr())
        })
    }

    fn kn_copied() -> *const c_char, or c"".as_ptr() => {
        with(|l| Ok(l.copied.as_ptr()))
    }

    fn kn_entry_at(node: u64, x: f64) -> c_int, or 0 => {
        let [x] = numbers([x])?;
        entry(node, |l, id| {
            l.ui.settle(l.ui.top(id));
            Ok(l.ui.entry_at(id, x) as c_int)
        })
    }

    fn kn_entry_width(node: u64) -> f32, or 0.0 => {
        entry(node, |l, id| Ok(l.ui.entry_width(id)))
    }
}

// Windows.

sized! { "KnPlace"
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
}

impl CPlace {
    fn read(&self, width: c_int, height: c_int) -> Checked<Place> {
        for sides in [self.anchor, self.gravity] {
            bits("the sides", sides as c_uint, 15)?;
        }
        for v in [self.width, self.height] {
            range("the size", v, 0..=c_int::MAX)?;
        }
        for v in [width, height] {
            range("the size of the popup", v, 1..=MOST)?;
        }
        Ok(Place {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            anchor: self.anchor,
            gravity: self.gravity,
            dx: self.dx,
            dy: self.dy,
            flip_x: self.flip_x != 0,
            flip_y: self.flip_y != 0,
            grab: self.grab != 0,
        })
    }
}

gives! {
    fn kn_window(title: *const c_char) -> c_int, or 0 => {
        let title = unsafe { text(title) }?;
        windows(|w| w.window(&title))
    }

    fn kn_popup(parent: c_int, place: *const CPlace, width: c_int, height: c_int) -> c_int, or 0 => {
        let place = unsafe { given(place) }?.read(width, height)?;
        with(|l| {
            window_of(&l.windows, parent, &[NORMAL, POPUP])?;
            let opened = l.windows.popup(parent, place, width, height);
            opened.ok_or_else(|| Refused(SYSTEM, "the desktop has no popups for it".into()))
        })
    }

    fn kn_popup_move(popup: c_int, place: *const CPlace, width: c_int, height: c_int) -> c_int, or 0 => {
        let place = unsafe { given(place) }?.read(width, height)?;
        with(|l| {
            window_of(&l.windows, popup, &[POPUP])?;
            Ok(l.windows.move_popup(popup, place, width, height) as c_int)
        })
    }

    fn kn_draw(window: c_int, top: u64, width: c_int, height: c_int) -> c_int, or 0 => {
        for v in [width, height] {
            range("the size", v, 1..=MOST)?;
        }
        on(top, |l, id| {
            window_of(&l.windows, window, &[NORMAL, POPUP, ICON])?;
            if !l.windows.is_ready(window) {
                return Ok(0);
            }
            let (w, h) = (width as u32, height as u32);
            l.ui.settle(id);
            l.pixels.clear();
            l.pixels.resize((w * h) as usize, 0);
            l.ui.paint_tree(id, &mut l.pixels, w as usize, 1.0);
            let shown = l.windows.show(window, (w, h), &l.pixels);
            shown.map(|_| 1).map_err(|e| Refused(SYSTEM, format!("can't draw: {e}")))
        })
    }
}

does! {
    fn kn_close(window: c_int) {
        if window == 0 {
            return Ok(());
        }
        with(|l| {
            window_of(&l.windows, window, &[NORMAL, POPUP, ICON])?;
            Ok(l.windows.close(window))
        })
    }

    fn kn_set_title(number: c_int, title: *const c_char) {
        let title = unsafe { text(title) }?;
        window(number, |w| w.set_title(number, &title))
    }

    fn kn_set_parent(number: c_int, parent: c_int) {
        with(|l| {
            window_of(&l.windows, number, &[NORMAL])?;
            if parent != 0 {
                window_of(&l.windows, parent, &[NORMAL])?;
            }
            if parent == number {
                return refuse(VALUE, "a window can't be its own parent");
            }
            Ok(l.windows.set_parent(number, parent))
        })
    }

    fn kn_set_limits(number: c_int, min_width: c_int, min_height: c_int, max_width: c_int, max_height: c_int) {
        for v in [min_width, min_height, max_width, max_height] {
            range("the limit", v, 0..=c_int::MAX)?;
        }
        if (max_width != 0 && max_width < min_width) || (max_height != 0 && max_height < min_height) {
            return refuse(VALUE, "the most is less than the least");
        }
        window(number, |w| w.set_limits(number, (min_width, min_height), (max_width, max_height)))
    }

    fn kn_set_state(number: c_int, state: c_int, set: c_int) {
        range("the state", state, 1..=2)?;
        window(number, |w| w.set_state(number, state, set != 0))
    }

    fn kn_minimize(number: c_int) {
        window(number, |w| w.minimize(number))
    }

    fn kn_start_move(number: c_int) {
        window(number, |w| w.start_move(number))
    }

    fn kn_start_resize(number: c_int, sides: c_int) {
        bits("the sides", sides as c_uint, 15)?;
        if sides == 0 || sides & 3 == 3 || sides & 12 == 12 {
            return refuse(VALUE, "it has to be a side or a corner");
        }
        window(number, |w| w.start_resize(number, sides))
    }

    fn kn_want_frame(window: c_int) {
        with(|l| {
            window_of(&l.windows, window, &[NORMAL, POPUP, ICON])?;
            Ok(l.windows.want_frame(window))
        })
    }

    fn kn_set_cursor(name: *const c_char) {
        let name = unsafe { text(name) }?;
        windows(|w| w.set_cursor(&name))
    }
}

// Events.

sized! { "KnEvent"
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
}

gives! {
    fn kn_fd() -> c_int, or -1 => {
        windows(|w| w.source() as c_int)
    }

    fn kn_timeout() -> c_int, or -1 => {
        windows(|w| w.timeout().unwrap_or(-1))
    }

    fn kn_next(to: *mut CEvent) -> c_int, or 0 => {
        let to = unsafe { room(to) }?;
        to.fd = -1;
        let Some(e) = windows(|w| w.next())? else { return Ok(0) };
        (to.kind, to.window, to.time, to.modifiers) = (e.kind, e.window, e.time, e.modifiers);
        (to.x, to.y, to.width, to.height, to.state) = (e.x, e.y, e.width, e.height, e.state);
        (to.button, to.down, to.precise) = (e.button, e.down, e.precise);
        (to.code, to.symbol, to.key, to.fd) = (e.code, e.symbol, e.key, e.handle as c_int);
        copy_text(&mut to.text, &e.text);
        Ok(1)
    }
}

does! {
    fn kn_flush() {
        windows(|w| w.flush())
    }

    fn kn_copy(formats: *const *const c_char, count: c_int) {
        let formats = unsafe { texts(formats, count) }?;
        windows(|w| w.copy(formats))
    }
}

sized! { "KnScreen"
struct CScreen {
    place: [c_int; 4],
    real: [c_int; 2],
    rate: c_int,
    scale: c_int,
    name: [c_char; 32],
}
}

/// Put as much of a list as fits there, and return how long all of it is.
unsafe fn lines(all: Vec<String>, buffer: *mut c_char, size: c_int) -> Checked<c_int> {
    let all = all.join("\n");
    range("the size", size, 0..=c_int::MAX)?;
    if size > 0 {
        unsafe { place(buffer) }?;
        copy_text(unsafe { std::slice::from_raw_parts_mut(buffer, size as usize) }, &all);
    }
    Ok(all.len() as c_int)
}

gives! {
    fn kn_screens(out: *mut CScreen, most: c_int) -> c_int, or 0 => {
        range("the number", most, 0..=c_int::MAX)?;
        let all = windows(|w| w.screens())?;
        for (i, s) in all.iter().enumerate().take(most as usize) {
            let to = unsafe { room(out.wrapping_add(i)) }?;
            to.place = [s.x, s.y, s.width, s.height];
            to.real = [s.real_width, s.real_height];
            (to.rate, to.scale) = (s.rate, s.scale);
            copy_text(&mut to.name, &s.name);
        }
        Ok(all.len() as c_int)
    }

    fn kn_formats(buffer: *mut c_char, size: c_int) -> c_int, or 0 => {
        let all = windows(|w| w.formats())?;
        unsafe { lines(all, buffer, size) }
    }

    fn kn_paste(format: *const c_char) -> c_int, or -1 => {
        let format = unsafe { text(format) }?;
        Ok(windows(|w| w.paste(&format))?.map_or(-1, |h| h.into_number() as c_int))
    }
}

// Dragging.

const ACTIONS: c_uint = 7;

gives! {
    fn kn_drag_icon(x: c_int, y: c_int) -> c_int, or 0 => {
        windows(|w| w.icon(x, y))
    }

    fn kn_drag(from: c_int, icon: c_int, formats: *const *const c_char, count: c_int, actions: c_int) -> c_int, or 0 => {
        let formats = unsafe { texts(formats, count) }?;
        bits("the actions", actions as c_uint, ACTIONS)?;
        with(|l| {
            window_of(&l.windows, from, &[NORMAL, POPUP])?;
            if icon != 0 {
                window_of(&l.windows, icon, &[ICON])?;
            }
            Ok(l.windows.drag(from, icon, formats, actions as u32) as c_int)
        })
    }

    fn kn_drag_formats(buffer: *mut c_char, size: c_int) -> c_int, or 0 => {
        let all = windows(|w| w.drag_formats())?;
        unsafe { lines(all, buffer, size) }
    }

    fn kn_drag_read(format: *const c_char) -> c_int, or -1 => {
        let format = unsafe { text(format) }?;
        Ok(windows(|w| w.drag_read(&format))?.map_or(-1, |h| h.into_number() as c_int))
    }
}

does! {
    fn kn_drag_answer(format: *const c_char, actions: c_int, best: c_int) {
        let format = if format.is_null() { None } else { Some(unsafe { text(format) }?) };
        for a in [actions, best] {
            bits("the actions", a as c_uint, ACTIONS)?;
        }
        windows(|w| w.drag_answer(format, actions as u32, best as u32))
    }

    fn kn_drag_finish(taken: c_int) {
        windows(|w| w.drag_finish(taken != 0))
    }

    fn kn_set_hotspot(icon: c_int, x: c_int, y: c_int) {
        with(|l| {
            window_of(&l.windows, icon, &[ICON])?;
            Ok(l.windows.set_hotspot(icon, x, y))
        })
    }
}
