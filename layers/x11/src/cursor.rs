// SPDX-License-Identifier: MIT
//! What the pointer looks like over each window.
//!
//! Apps choose from a font with drawings of pointers, or bring pictures that a
//! library has loaded from a theme. Where we know what is meant, the user gets
//! the pointers of the desktop.
use crate::font;
use crate::server::*;
use crate::surface::Surface;
use bw_abi::keep;
use bwwm::{Shape, MAX_CURSOR};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use x11rb_protocol::protocol::xfixes::{GetCursorImageAndNameReply, GetCursorImageReply};
use x11rb_protocol::protocol::xproto::{CreateCursorRequest, CreateGlyphCursorRequest};

/// Windows and grabs go on with one after the app has freed it.
pub type Cursor = Rc<RefCell<Look>>;

#[derive(Clone, PartialEq)]
pub enum Look {
    Shape(Shape),
    Image(Rc<Image>),
}

keep!(
    enum Look {
        Shape(shape),
        Image(image),
    }
);

#[derive(PartialEq)]
pub struct Image {
    pub pixels: Vec<u32>,
    pub size: (u32, u32),
    pub hot: (u32, u32),
}

keep!(struct Image { pixels, size, hot });

#[derive(Default)]
pub struct Pointer {
    /// What the compositor was last told.
    shown: Option<Look>,
    /// The top that it was for. The compositor starts anew on each.
    on: Option<u32>,
    /// On our own title bar or margin.
    pub frame: Option<(u32, Shape)>,
    /// How often each app has asked to hide it.
    hidden: BTreeMap<u32, u32>,
}

keep!(struct Pointer { shown, on, frame, hidden });

/// The names that themes use.
fn by_name(name: &[u8]) -> Option<Shape> {
    Some(match name {
        b"default" | b"left_ptr" | b"arrow" | b"top_left_arrow" => Shape::Arrow,
        b"none" => Shape::Nothing,
        b"text" | b"xterm" | b"ibeam" => Shape::Text,
        b"pointer" | b"hand" | b"hand1" | b"hand2" | b"pointing_hand" => Shape::Hand,
        b"cross" | b"crosshair" | b"tcross" | b"cell" => Shape::Cross,
        b"move" | b"fleur" | b"all-scroll" | b"size_all" | b"grab" | b"grabbing" | b"openhand" | b"closedhand" => {
            Shape::Move
        }
        b"wait" | b"watch" => Shape::Wait,
        b"progress" | b"left_ptr_watch" | b"half-busy" => Shape::Progress,
        b"not-allowed" | b"no-drop" | b"dnd-no-drop" | b"crossed_circle" | b"forbidden" | b"circle" => Shape::Forbidden,
        b"help" | b"question_arrow" | b"whats_this" | b"left_ptr_help" => Shape::Help,
        b"ns-resize" | b"n-resize" | b"s-resize" | b"row-resize" | b"top_side" | b"bottom_side" | b"size_ver"
        | b"sb_v_double_arrow" | b"split_v" | b"v_double_arrow" => Shape::ResizeY,
        b"ew-resize" | b"e-resize" | b"w-resize" | b"col-resize" | b"left_side" | b"right_side" | b"size_hor"
        | b"sb_h_double_arrow" | b"split_h" | b"h_double_arrow" => Shape::ResizeX,
        b"nwse-resize" | b"nw-resize" | b"se-resize" | b"top_left_corner" | b"bottom_right_corner" | b"size_fdiag" => {
            Shape::ResizeDown
        }
        b"nesw-resize" | b"ne-resize" | b"sw-resize" | b"top_right_corner" | b"bottom_left_corner" | b"size_bdiag" => {
            Shape::ResizeUp
        }
        b"copy" | b"dnd-copy" => Shape::Copy,
        _ => return None,
    })
}

/// The places in the traditional font of pointers.
fn by_glyph(glyph: u16) -> Shape {
    match glyph {
        // Four kinds of crosses.
        30 | 32 | 34 | 90 | 130 => Shape::Cross,
        12 | 136 => Shape::ResizeUp,
        14 | 120 | 134 => Shape::ResizeDown,
        16 | 42 | 116 | 138 => Shape::ResizeY,
        70 | 96 | 108 => Shape::ResizeX,
        0 | 24 | 88 => Shape::Forbidden,
        26 | 150 => Shape::Wait,
        52 => Shape::Move,
        58 | 60 => Shape::Hand,
        92 => Shape::Help,
        152 => Shape::Text,
        _ => Shape::Arrow,
    }
}

fn color(r: u16, g: u16, b: u16) -> u32 {
    let part = |v: u16| v as u32 >> 8;
    0xff00_0000 | part(r) << 16 | part(g) << 8 | part(b)
}

/// A picture that the compositor takes. Larger ones lose what is too far away.
pub fn image(s: &Surface, hot: (i32, i32)) -> Look {
    let max = MAX_CURSOR as i32;
    let hot = (hot.0.clamp(0, s.w - 1), hot.1.clamp(0, s.h - 1));
    let start = |hot: i32| (hot - max + 1).max(0);
    let (x0, y0) = (start(hot.0), start(hot.1));
    let (w, h) = ((s.w - x0).min(max), (s.h - y0).min(max));
    let part = |y: i32| &s.row(y)[x0 as usize..(x0 + w) as usize];
    let pixels: Vec<u32> = (y0..y0 + h).flat_map(part).copied().collect();
    if pixels.iter().all(|p| p >> 24 == 0) {
        return Look::Shape(Shape::Nothing);
    }
    Look::Image(Rc::new(Image { pixels, size: (w as u32, h as u32), hot: ((hot.0 - x0) as u32, (hot.1 - y0) as u32) }))
}

impl Server {
    pub fn cursor(&self, id: u32) -> Res<Cursor> {
        match self.things.get(&id) {
            Some(Thing::Cursor(c)) => Ok(c.clone()),
            _ => Err(Fail(BAD_CURSOR, id)),
        }
    }

    pub fn insert_cursor(&mut self, c: u32, id: u32, look: Look) -> Res {
        self.insert(c, id, Thing::Cursor(Rc::new(RefCell::new(look))))
    }

    /// Drawn with two colors.
    pub fn create_cursor(&mut self, c: u32, r: CreateCursorRequest) -> Res {
        let source = self.pixmap(r.source)?;
        let mask = if r.mask == 0 { None } else { Some(self.pixmap(r.mask)?) };
        let (source, mask) = (source.borrow(), mask.as_ref().map(|m| m.borrow()));
        // The invisible pointer of GTK 3 points just past its single pixel.
        let wrong = mask.as_ref().is_some_and(|m| m.depth != 1 || (m.w, m.h) != (source.w, source.h));
        if source.depth != 1 || wrong || r.x as i32 > source.w || r.y as i32 > source.h {
            return Err(Fail(BAD_MATCH, r.source));
        }
        let (front, back) =
            (color(r.fore_red, r.fore_green, r.fore_blue), color(r.back_red, r.back_green, r.back_blue));
        let mut s = Surface::new(source.w, source.h, 32);
        for y in 0..s.h {
            for x in 0..s.w {
                let on = mask.as_ref().is_none_or(|m| m.get(x, y) != 0);
                s.row_mut(y)[x as usize] = match source.get(x, y) {
                    _ if !on => 0,
                    0 => back,
                    _ => front,
                };
            }
        }
        let look = image(&s, (r.x as i32, r.y as i32));
        drop((source, mask));
        self.insert_cursor(c, r.cid, look)
    }

    pub fn create_glyph_cursor(&mut self, c: u32, r: CreateGlyphCursorRequest) -> Res {
        self.check_font(r.source_font)?;
        if r.mask_font != 0 {
            self.check_font(r.mask_font)?;
        }
        if matches!(self.things.get(&r.source_font), Some(Thing::Font { cursors: true })) {
            return self.insert_cursor(c, r.cid, Look::Shape(by_glyph(r.source_char)));
        }
        // A letter, or more likely a space to have none.
        let source = self.glyphs.get(r.source_char);
        let mask = if r.mask_font == 0 { &[0xff; 13] } else { self.glyphs.get(r.mask_char) };
        let (front, back) =
            (color(r.fore_red, r.fore_green, r.fore_blue), color(r.back_red, r.back_green, r.back_blue));
        let mut s = Surface::new(font::WIDTH, font::ASCENT + font::DESCENT, 32);
        for (y, (source, mask)) in source.iter().zip(mask).enumerate() {
            for (x, p) in s.row_mut(y as i32).iter_mut().enumerate() {
                let bit = 0x80 >> x;
                *p = match source & bit {
                    _ if mask & bit == 0 => 0,
                    0 => back,
                    _ => front,
                };
            }
        }
        self.insert_cursor(c, r.cid, image(&s, (0, font::ASCENT)))
    }

    /// Libraries say what a picture from a theme is meant to be.
    pub fn name_cursor(&mut self, id: u32, name: &[u8]) -> Res {
        let cursor = self.cursor(id)?;
        if let Some(shape) = by_name(name) {
            *cursor.borrow_mut() = Look::Shape(shape);
        }
        Ok(())
    }

    /// Have one look like another, wherever it is used.
    pub fn change_cursor(&mut self, from: u32, to: u32) -> Res {
        let look = self.cursor(from)?.borrow().clone();
        *self.cursor(to)?.borrow_mut() = look;
        Ok(())
    }

    pub fn set_window_cursor(&mut self, window: u32, id: u32) -> Res {
        self.window(window)?;
        let cursor = if id == 0 { None } else { Some(self.cursor(id)?) };
        // The root's is ours.
        if Self::owner(window) != 0 {
            self.windows.get_mut(&window).unwrap().cursor = cursor;
        }
        Ok(())
    }

    pub fn hide_pointer(&mut self, c: u32, hide: bool) {
        let count = self.pointer.hidden.entry(c).or_default();
        *count = if hide { count.saturating_add(1) } else { count.saturating_sub(1) };
        self.pointer.hidden.retain(|_, n| *n != 0);
    }

    pub fn forget_pointer(&mut self, c: u32) {
        self.pointer.hidden.remove(&c);
    }

    fn cursor_of(&self, window: u32) -> Option<Look> {
        let line = self.line(window);
        line.iter().find_map(|w| self.windows.get(w)?.cursor.as_ref()).map(|c| c.borrow().clone())
    }

    /// Tell the compositor what the pointer should look like now, if that is
    /// up to us.
    pub fn show_pointer(&mut self) {
        let frame = self.pointer.frame.filter(|_| self.input.over.is_none());
        let Some(on) = self.input.over.or(frame.map(|f| f.0)) else {
            self.pointer.on = None;
            return;
        };
        let look = if let Some((_, shape)) = frame {
            Look::Shape(shape)
        } else if self.pointer.hidden.keys().any(|c| self.same_app(*c, Self::owner(on))) {
            Look::Shape(Shape::Nothing)
        } else {
            let grab = self.input.pointer_grab;
            let from = match grab {
                // Over other windows it stays that of the one with the grab.
                Some(g) if !self.line(self.input.inside).contains(&g.window) => g.window,
                _ => self.input.inside,
            };
            let chosen = self.input.grab_cursor.as_ref().filter(|_| grab.is_some());
            let chosen = chosen.map(|c| c.borrow().clone()).or_else(|| self.cursor_of(from));
            chosen.unwrap_or(Look::Shape(Shape::Arrow))
        };
        if self.pointer.on == Some(on) && self.pointer.shown.as_ref() == Some(&look) {
            return;
        }
        let r = match &look {
            Look::Shape(s) => self.display.pointer(*s),
            Look::Image(i) => self.display.pointer_image(&i.pixels, i.size, i.hot),
        };
        self.sent(r);
        self.pointer.on = Some(on);
        self.pointer.shown = Some(look);
    }

    /// What the pointer looks like is for the app that it is over.
    pub fn send_cursor(&mut self, c: u32, with_name: bool) {
        let over = self.input.over.is_some_and(|t| self.same_app(c, Self::owner(t)));
        let mut r = GetCursorImageReply { width: 1, height: 1, cursor_image: vec![0], ..Default::default() };
        if let Some(Look::Image(i)) = self.pointer.shown.as_ref().filter(|_| over) {
            (r.width, r.height) = (i.size.0 as u16, i.size.1 as u16);
            (r.xhot, r.yhot) = (i.hot.0 as u16, i.hot.1 as u16);
            r.cursor_image = i.pixels.clone();
        }
        if over {
            (r.x, r.y) = (self.input.pointer.0 as i16, self.input.pointer.1 as i16);
        }
        if !with_name {
            return self.reply(c, r);
        }
        let r = GetCursorImageAndNameReply {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
            xhot: r.xhot,
            yhot: r.yhot,
            cursor_image: r.cursor_image,
            ..Default::default()
        };
        self.reply(c, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures() {
        let mut s = Surface::new(200, 10, 32);
        assert!(image(&s, (0, 0)) == Look::Shape(Shape::Nothing));
        s.row_mut(5)[150] = 0xff00_00ff;
        let Look::Image(i) = image(&s, (150, 5)) else { panic!() };
        assert_eq!((i.size, i.hot), ((MAX_CURSOR, 10), (MAX_CURSOR - 1, 5)));
        assert_eq!(i.pixels[(5 * MAX_CURSOR + MAX_CURSOR - 1) as usize], 0xff00_00ff);
    }
}
