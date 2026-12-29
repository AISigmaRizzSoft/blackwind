// SPDX-License-Identifier: MIT
//! Drawing requests of the core protocol.
use crate::font;
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::*;
use bw_abi::keep;
use std::cell::RefCell;
use std::rc::Rc;
use x11rb_protocol::protocol::xproto::*;

/// A graphics context.
#[derive(Clone)]
pub struct Gc {
    mode: Mode,
    foreground: u32,
    background: u32,
    line_width: i32,
    line_style: LineStyle,
    cap: CapStyle,
    join: JoinStyle,
    fill: FillStyle,
    rule: FillRule,
    tile: Option<Shared>,
    stipple: Option<Shared>,
    pattern: (i32, i32),
    inferiors: bool,
    exposures: bool,
    clip_at: (i32, i32),
    pub clip: Option<Region>,
    dash_offset: u32,
    dashes: Vec<u8>,
    arc: ArcMode,
}

keep!(
    struct Gc {
        mode, foreground, background, line_width, line_style as u32, cap as u32, join as u32, fill as u32,
        rule as u32, tile, stipple, pattern, inferiors, exposures, clip_at, clip, dash_offset, dashes, arc as u32
    }
);

impl Gc {
    pub fn set_clip(&mut self, clip: Option<Region>, at: (i32, i32)) {
        (self.clip, self.clip_at) = (clip, at);
    }
}

/// Pixels to draw on.
pub struct Target {
    pub surface: Shared,
    /// Where the drawable starts in there.
    pub x: i32,
    pub y: i32,
    pub clip: Region,
    /// The drawable's own, which may be another one than that of the window around it.
    pub depth: u8,
    /// The window whose pixels these are.
    pub top: Option<u32>,
}

/// Where a bitmap is set.
pub fn bitmap_region(s: &Surface) -> Region {
    let mut all = Region::default();
    for y in 0..s.h {
        runs(s.row(y).iter().map(|p| p & 1 != 0), |a, b| all.add(Rect { x0: a, y0: y, x1: b, y1: y + 1 }));
    }
    all
}

fn runs(bits: impl Iterator<Item = bool>, mut each: impl FnMut(i32, i32)) {
    let mut start = None;
    let mut end = 0;
    for (i, set) in bits.enumerate() {
        end = i as i32 + 1;
        match (set, start) {
            (true, None) => start = Some(i as i32),
            (false, Some(a)) => {
                each(a, i as i32);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(a) = start {
        each(a, end);
    }
}

fn rect(r: &Rectangle) -> Rect {
    Rect::new(r.x as i32, r.y as i32, r.width as i32, r.height as i32)
}

impl Server {
    pub fn gc(&self, id: u32) -> Res<&Gc> {
        match self.things.get(&id) {
            Some(Thing::Gc(g)) => Ok(g),
            _ => Err(Fail(BAD_GC, id)),
        }
    }

    pub fn gc_mut(&mut self, id: u32) -> Res<&mut Gc> {
        match self.things.get_mut(&id) {
            Some(Thing::Gc(g)) => Ok(g),
            _ => Err(Fail(BAD_GC, id)),
        }
    }

    pub fn create_gc(&mut self, c: u32, r: CreateGCRequest) -> Res {
        self.drawable_depth(r.drawable)?;
        let a = &r.value_list;
        let gc = Gc {
            mode: Mode::COPY,
            foreground: 0,
            background: 1,
            line_width: 0,
            line_style: LineStyle::SOLID,
            cap: CapStyle::BUTT,
            join: JoinStyle::MITER,
            fill: FillStyle::SOLID,
            rule: FillRule::EVEN_ODD,
            tile: None,
            stipple: None,
            pattern: (0, 0),
            inferiors: false,
            exposures: true,
            clip_at: (0, 0),
            clip: None,
            dash_offset: 0,
            dashes: vec![4, 4],
            arc: ArcMode::PIE_SLICE,
        };
        let change = ChangeGCAux {
            function: a.function,
            plane_mask: a.plane_mask,
            foreground: a.foreground,
            background: a.background,
            line_width: a.line_width,
            line_style: a.line_style,
            cap_style: a.cap_style,
            join_style: a.join_style,
            fill_style: a.fill_style,
            fill_rule: a.fill_rule,
            tile: a.tile,
            stipple: a.stipple,
            tile_stipple_x_origin: a.tile_stipple_x_origin,
            tile_stipple_y_origin: a.tile_stipple_y_origin,
            font: a.font,
            subwindow_mode: a.subwindow_mode,
            graphics_exposures: a.graphics_exposures,
            clip_x_origin: a.clip_x_origin,
            clip_y_origin: a.clip_y_origin,
            clip_mask: a.clip_mask,
            dash_offset: a.dash_offset,
            dashes: a.dashes,
            arc_mode: a.arc_mode,
        };
        let gc = self.changed_gc(gc, &change)?;
        self.insert(c, r.cid, Thing::Gc(Box::new(gc)))
    }

    fn changed_gc(&self, mut g: Gc, a: &ChangeGCAux) -> Res<Gc> {
        macro_rules! take {
            ($($to:expr, $from:ident;)*) => { $(if let Some(v) = a.$from { $to = v; })* };
        }
        take! {
            g.mode.function, function;
            g.mode.planes, plane_mask;
            g.foreground, foreground;
            g.background, background;
            g.line_style, line_style;
            g.cap, cap_style;
            g.join, join_style;
            g.fill, fill_style;
            g.rule, fill_rule;
            g.dash_offset, dash_offset;
            g.arc, arc_mode;
        }
        let short = |v: i32| v as i16 as i32;
        g.line_width = a.line_width.map_or(g.line_width, |w| w as u16 as i32);
        g.pattern.0 = a.tile_stipple_x_origin.map_or(g.pattern.0, short);
        g.pattern.1 = a.tile_stipple_y_origin.map_or(g.pattern.1, short);
        g.clip_at.0 = a.clip_x_origin.map_or(g.clip_at.0, short);
        g.clip_at.1 = a.clip_y_origin.map_or(g.clip_at.1, short);
        g.inferiors = a.subwindow_mode.map_or(g.inferiors, |m| m == SubwindowMode::INCLUDE_INFERIORS);
        g.exposures = a.graphics_exposures.map_or(g.exposures, |e| e != 0);
        if let Some(t) = a.tile {
            g.tile = Some(self.pixmap(t)?);
        }
        if let Some(s) = a.stipple {
            g.stipple = Some(self.pixmap(s)?);
        }
        if let Some(d) = a.dashes {
            g.dashes = vec![d as u8; 2];
            if d as u8 == 0 {
                return Err(Fail(BAD_VALUE, 0));
            }
        }
        match a.clip_mask {
            Some(0) => g.clip = None,
            Some(m) => g.clip = Some(bitmap_region(&self.pixmap(m)?.borrow())),
            None => {}
        }
        Ok(g)
    }

    pub fn change_gc(&mut self, r: ChangeGCRequest) -> Res {
        let new = self.changed_gc(self.gc(r.gc)?.clone(), &r.value_list)?;
        *self.gc_mut(r.gc)? = new;
        Ok(())
    }

    pub fn copy_gc(&mut self, r: CopyGCRequest) -> Res {
        let from = self.gc(r.src_gc)?.clone();
        let to = self.gc_mut(r.dst_gc)?;
        let mask = u32::from(r.value_mask);
        let mut bit = 0;
        let mut copy = |to: &mut dyn FnMut()| {
            if mask >> bit & 1 != 0 {
                to();
            }
            bit += 1;
        };
        // In the order of the bits.
        copy(&mut || to.mode.function = from.mode.function);
        copy(&mut || to.mode.planes = from.mode.planes);
        copy(&mut || to.foreground = from.foreground);
        copy(&mut || to.background = from.background);
        copy(&mut || to.line_width = from.line_width);
        copy(&mut || to.line_style = from.line_style);
        copy(&mut || to.cap = from.cap);
        copy(&mut || to.join = from.join);
        copy(&mut || to.fill = from.fill);
        copy(&mut || to.rule = from.rule);
        copy(&mut || to.tile = from.tile.clone());
        copy(&mut || to.stipple = from.stipple.clone());
        copy(&mut || to.pattern.0 = from.pattern.0);
        copy(&mut || to.pattern.1 = from.pattern.1);
        copy(&mut || {}); // the font, of which there is only one
        copy(&mut || to.inferiors = from.inferiors);
        copy(&mut || to.exposures = from.exposures);
        copy(&mut || to.clip_at.0 = from.clip_at.0);
        copy(&mut || to.clip_at.1 = from.clip_at.1);
        copy(&mut || to.clip = from.clip.clone());
        copy(&mut || to.dash_offset = from.dash_offset);
        copy(&mut || to.dashes = from.dashes.clone());
        copy(&mut || to.arc = from.arc);
        Ok(())
    }

    pub fn set_dashes(&mut self, r: SetDashesRequest) -> Res {
        if r.dashes.is_empty() || r.dashes.contains(&0) {
            return Err(Fail(BAD_VALUE, 0));
        }
        let g = self.gc_mut(r.gc)?;
        g.dash_offset = r.dash_offset as u32;
        g.dashes = r.dashes.to_vec();
        if g.dashes.len() % 2 == 1 {
            g.dashes.extend_from_within(..);
        }
        Ok(())
    }

    pub fn set_clip(&mut self, r: SetClipRectanglesRequest) -> Res {
        let clip = Self::region_of(&r.rectangles)?;
        let g = self.gc_mut(r.gc)?;
        g.clip_at = (r.clip_x_origin as i32, r.clip_y_origin as i32);
        g.clip = Some(clip);
        Ok(())
    }

    /// For a window that can be seen, the one whose pixels it is drawn on, those,
    /// and which part of them and where the window is.
    pub fn canvas_of(&self, id: u32) -> Option<(u32, Shared, Region, (i32, i32))> {
        let root = (id != ROOT && self.is_visible(id)).then(|| self.canvas_root(id))?;
        let canvas = self.canvas(root)?;
        Some((root, canvas, (*self.visible(id, false)).clone(), self.origin(id)))
    }

    /// Where to draw for a window or pixmap.
    pub fn target(&self, id: u32, inferiors: bool) -> Res<Target> {
        if let Some(w) = self.windows.get(&id) {
            if w.input_only {
                return Err(Fail(BAD_MATCH, id));
            }
            if let Some((top, canvas, clip, (x, y))) = self.canvas_of(id) {
                // The pixels matter from now on.
                canvas.borrow_mut().settle();
                let clip = if inferiors { (*self.visible(id, true)).clone() } else { clip };
                return Ok(Target { surface: canvas, x, y, clip, depth: w.depth, top: Some(top) });
            }
            // Drawing on what can't be seen has no effect.
            let surface = Rc::new(RefCell::new(Surface::new(0, 0, w.depth)));
            return Ok(Target { surface, x: 0, y: 0, clip: Region::default(), depth: w.depth, top: None });
        }
        let surface = self.pixmap(id).map_err(|_| Fail(BAD_DRAWABLE, id))?;
        crate::gpu::pulled(&surface);
        let (clip, depth) = (surface.borrow().bounds().into(), surface.borrow().depth);
        Ok(Target { surface, x: 0, y: 0, clip, depth, top: None })
    }

    /// The same with what a graphics context says.
    fn target_for(&self, drawable: u32, gc: u32) -> Res<(Target, Gc)> {
        let g = self.gc(gc)?.clone();
        let mut t = self.target(drawable, g.inferiors)?;
        if let Some(c) = &g.clip {
            t.clip = t.clip.meet(&c.moved(t.x + g.clip_at.0, t.y + g.clip_at.1));
        }
        Ok((t, g))
    }

    /// Something was drawn in this area of the pixels.
    pub fn drew(&mut self, t: &Target, area: &Rect) {
        if let Some(top) = t.top.filter(|_| !t.clip.is_empty()) {
            self.mark_drawn(top);
        }
        t.surface.borrow().push();
        if !self.damages.is_empty() {
            self.hurt(t.top, Some(&t.surface), &t.clip.within(area));
        }
    }

    /// Fill areas given in the drawable's own coordinates.
    fn paint(&mut self, t: &Target, g: &Gc, rects: &[Rect]) -> Res {
        self.paint_with(t, g, rects, g.foreground, g.fill)
    }

    fn paint_with(&mut self, t: &Target, g: &Gc, rects: &[Rect], color: u32, style: FillStyle) -> Res {
        let rects: Vec<Rect> = rects.iter().map(|r| r.moved(t.x, t.y)).collect();
        let (x, y) = (t.x + g.pattern.0, t.y + g.pattern.1);
        // The pattern may be the very surface that is drawn on.
        let copy = |s: &Shared| {
            let s = s.borrow();
            s.part(s.bounds())
        };
        let (tile, stipple) = (g.tile.as_ref().map(copy), g.stipple.as_ref().map(copy));
        let paint = match (style, &tile, &stipple) {
            (FillStyle::TILED, Some(p), _) => Paint::Tile(p, x, y),
            (FillStyle::STIPPLED, _, Some(p)) => Paint::Stipple(p, x, y, color, None),
            (FillStyle::OPAQUE_STIPPLED, _, Some(p)) => Paint::Stipple(p, x, y, color, Some(g.background)),
            _ => Paint::Color(color),
        };
        fill(&mut t.surface.borrow_mut(), &t.clip, &rects, &paint, g.mode);
        let all = rects.iter().filter(|r| !r.is_empty()).copied().reduce(|a, b| a.around(&b));
        self.drew(t, &all.unwrap_or_default());
        Ok(())
    }

    pub fn clear_area(&mut self, r: ClearAreaRequest) -> Res {
        let w = self.window(r.window)?;
        if w.input_only {
            return Err(Fail(BAD_MATCH, r.window));
        }
        let full = |v: u16, all: i32, from: i16| if v == 0 { all - from as i32 } else { v as i32 };
        let area = Rect::new(r.x as i32, r.y as i32, full(r.width, w.w, r.x), full(r.height, w.h, r.y));
        if r.window == ROOT || !self.is_visible(r.window) {
            return Ok(());
        }
        let (x, y) = self.origin(r.window);
        let part = self.visible(r.window, false).within(&area.moved(x, y));
        self.expose(r.window, &part, r.exposures);
        Ok(())
    }

    /// A part of a drawable, and which of it there is, both counted from the
    /// part's corner.
    fn source(&self, c: u32, id: u32, area: Rect, inferiors: bool) -> Res<(Surface, Region)> {
        if self.windows.contains_key(&id) && !self.may_watch(c, id) {
            return Err(Fail(BAD_ACCESS, id));
        }
        let t = self.target(id, inferiors)?;
        let there = t.clip.within(&area.moved(t.x, t.y)).moved(-t.x - area.x0, -t.y - area.y0);
        let mut part = t.surface.borrow().part(there.bounds().moved(t.x + area.x0, t.y + area.y0));
        part.depth = t.depth;
        Ok((part, there))
    }

    fn copy_from(
        &mut self,
        c: u32,
        r: &CopyAreaRequest,
        change: impl Fn(&Gc, &mut Surface, u8) -> Res,
        opcode: u8,
    ) -> Res {
        let (t, g) = self.target_for(r.dst_drawable, r.gc)?;
        let area = Rect::new(r.src_x as i32, r.src_y as i32, r.width as i32, r.height as i32);
        let (mut part, there) = self.source(c, r.src_drawable, area, g.inferiors)?;
        change(&g, &mut part, t.depth)?;
        let (x, y) = (t.x + r.dst_x as i32, t.y + r.dst_y as i32);
        let corner = there.bounds();
        let clip = t.clip.meet(&there.moved(x, y));
        copy(&mut t.surface.borrow_mut(), &clip, &part, x + corner.x0, y + corner.y0, g.mode);
        // What wasn't there to copy shows the background, and is up to the app.
        let mut missing = Region::from(Rect::new(0, 0, r.width as i32, r.height as i32)).minus(&there);
        if t.top.is_some() {
            missing = missing.moved(x, y).meet(&t.clip);
            self.clear(r.dst_drawable, &missing);
            missing = missing.moved(-t.x, -t.y);
        } else {
            missing = missing.moved(r.dst_x as i32, r.dst_y as i32);
        }
        if g.exposures {
            let n = missing.rects().len();
            for (i, m) in missing.rects().iter().enumerate() {
                let e = GraphicsExposureEvent {
                    response_type: GRAPHICS_EXPOSURE_EVENT,
                    sequence: 0,
                    drawable: r.dst_drawable,
                    x: m.x0 as u16,
                    y: m.y0 as u16,
                    width: m.w() as u16,
                    height: m.h() as u16,
                    minor_opcode: 0,
                    count: (n - 1 - i) as u16,
                    major_opcode: opcode,
                };
                self.event(c, e);
            }
            if n == 0 {
                let e = NoExposureEvent {
                    response_type: NO_EXPOSURE_EVENT,
                    sequence: 0,
                    drawable: r.dst_drawable,
                    minor_opcode: 0,
                    major_opcode: opcode,
                };
                self.event(c, e);
            }
        }
        self.drew(&t, &Rect::new(x, y, r.width as i32, r.height as i32));
        Ok(())
    }

    pub fn copy_area(&mut self, c: u32, r: CopyAreaRequest) -> Res {
        let same = |_: &Gc, s: &mut Surface, depth: u8| if s.depth == depth { Ok(()) } else { Err(Fail(BAD_MATCH, 0)) };
        self.copy_from(c, &r, same, COPY_AREA_REQUEST)
    }

    pub fn copy_plane(&mut self, c: u32, r: CopyPlaneRequest) -> Res {
        if !r.bit_plane.is_power_of_two() {
            return Err(Fail(BAD_VALUE, r.bit_plane));
        }
        let plane = r.bit_plane;
        let r = CopyAreaRequest {
            src_drawable: r.src_drawable,
            dst_drawable: r.dst_drawable,
            gc: r.gc,
            src_x: r.src_x,
            src_y: r.src_y,
            dst_x: r.dst_x,
            dst_y: r.dst_y,
            width: r.width,
            height: r.height,
        };
        let color = |g: &Gc, s: &mut Surface, depth: u8| {
            let limit = depth_mask(depth);
            let color = |p: u32| if p & plane != 0 { g.foreground } else { g.background };
            s.pixels.iter_mut().for_each(|p| *p = color(*p) & limit);
            s.depth = depth;
            Ok(())
        };
        self.copy_from(c, &r, color, COPY_PLANE_REQUEST)
    }

    // Shapes.

    /// Points may each count from the one before.
    fn points(list: &[WirePoint], relative: bool) -> Vec<(i32, i32)> {
        let mut last = (0, 0);
        let mut out = Vec::with_capacity(list.len());
        for (i, p) in list.iter().enumerate() {
            let p = (p.x as i32, p.y as i32);
            last = if relative && i > 0 { (last.0 + p.0, last.1 + p.1) } else { p };
            out.push(last);
        }
        out
    }

    pub fn poly_point(&mut self, r: PolyPointRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        let points = Self::points(&r.points, r.coordinate_mode == CoordMode::PREVIOUS);
        let rects: Vec<Rect> = points.iter().map(|p| Rect::new(p.0, p.1, 1, 1)).collect();
        self.paint_with(&t, &g, &rects, g.foreground, FillStyle::SOLID)
    }

    /// Lines from point to point. Where thin ones cross, the pixel is drawn
    /// each time, which matters for functions such as xor. Wide ones are drawn
    /// as one shape.
    fn stroke(&mut self, t: &Target, g: &Gc, paths: &[Vec<(i32, i32)>]) -> Res {
        let area = t.clip.bounds().moved(-t.x, -t.y);
        let thin = g.line_width == 0;
        let mut parts = [vec![], vec![]];
        let mut enough = 1 << 18;
        for (i, path) in paths.iter().enumerate() {
            if g.line_style == LineStyle::SOLID {
                self.stroke_path(g, path, area, &mut parts[0]);
            } else {
                dash(g, path, area, |line, on| {
                    if on || g.line_style == LineStyle::DOUBLE_DASH {
                        let out = &mut parts[!on as usize];
                        self.stroke_path(g, &line, area, out);
                        if !thin && out.len() > enough {
                            *out = distinct(std::mem::take(out));
                            enough = out.len() * 2 + (1 << 18);
                        }
                    }
                });
            }
            // Thin ones can wait for each other, unless there are too many.
            if !thin || i + 1 == paths.len() || parts[0].len() + parts[1].len() > 1 << 16 {
                let [on, off] = std::mem::take(&mut parts).map(|p| if thin { p } else { distinct(p) });
                self.paint_with(t, g, &off, g.background, g.fill)?;
                self.paint(t, g, &on)?;
            }
        }
        Ok(())
    }

    fn stroke_path(&self, g: &Gc, path: &[(i32, i32)], area: Rect, out: &mut Vec<Rect>) {
        let closed = path.len() > 2 && path.first() == path.last();
        if g.line_width <= 1 && (g.line_width == 0 || g.line_style == LineStyle::SOLID) {
            for (i, l) in path.windows(2).enumerate() {
                let end =
                    i + 2 == path.len() && !closed && g.cap != CapStyle::NOT_LAST && g.line_style == LineStyle::SOLID;
                thin_line(out, l[0], l[1], end, area);
            }
            return;
        }
        // Pixels are points here, so shift to their middle.
        let points: Vec<Point> = path.iter().map(|p| (p.0 as f64 + 0.5, p.1 as f64 + 0.5)).collect();
        let width = g.line_width.max(1) as f64;
        let round = |p: Point| arc(p.0 - width / 2.0, p.1 - width / 2.0, width, width, 0, 360 * 64);
        let n = points.len();
        let mut enough = 1 << 16;
        for (i, l) in points.windows(2).enumerate() {
            // Long paths go over the same pixels again and again.
            if out.len() > enough {
                *out = distinct(std::mem::take(out));
                enough = out.len() * 2 + (1 << 16);
            }
            let mut add = |outline: Vec<Point>| polygon(out, &[outline], FillRule::WINDING, area);
            let longer = |end: bool| if end && !closed && g.cap == CapStyle::PROJECTING { width / 2.0 } else { 0.0 };
            if l[0] != l[1] || n == 2 {
                add(wide_line(l[0], l[1], width, (longer(i == 0), longer(i + 2 == n))));
            }
            let next = points.get(i + 2).or(points.get(1).filter(|_| closed));
            if let Some(next) = next {
                if g.join == JoinStyle::ROUND {
                    add(round(l[1]));
                } else if let Some(mut m) = miter(l[0], l[1], *next, width) {
                    if g.join == JoinStyle::BEVEL && m.len() == 4 {
                        m.remove(2);
                    }
                    add(m);
                }
            }
        }
        if g.cap == CapStyle::ROUND && !closed {
            [points.first(), points.last()]
                .into_iter()
                .flatten()
                .for_each(|p| polygon(out, &[round(*p)], FillRule::WINDING, area));
        }
    }

    pub fn poly_line(&mut self, r: PolyLineRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        let points = Self::points(&r.points, r.coordinate_mode == CoordMode::PREVIOUS);
        self.stroke(&t, &g, &[points])
    }

    pub fn poly_segment(&mut self, r: PolySegmentRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        let line = |s: &Segment| vec![(s.x1 as i32, s.y1 as i32), (s.x2 as i32, s.y2 as i32)];
        self.stroke(&t, &g, &r.segments.iter().map(line).collect::<Vec<_>>())
    }

    pub fn poly_rectangle(&mut self, r: PolyRectangleRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        let outline = |r: &Rectangle| {
            let (x, y) = (r.x as i32, r.y as i32);
            let (x1, y1) = (x + r.width as i32, y + r.height as i32);
            vec![(x, y), (x1, y), (x1, y1), (x, y1), (x, y)]
        };
        self.stroke(&t, &g, &r.rectangles.iter().map(outline).collect::<Vec<_>>())
    }

    pub fn poly_arc(&mut self, r: PolyArcRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        let area = t.clip.bounds().moved(-t.x, -t.y);
        for a in r.arcs.iter() {
            let mut out = vec![];
            // The area between two ellipses, or a slice of it.
            let half = g.line_width.max(1) as f64 / 2.0;
            let (x, y) = (a.x as f64 + 0.5, a.y as f64 + 0.5);
            let (w, h) = (a.width as f64, a.height as f64);
            let (from, by) = (a.angle1 as i32, a.angle2 as i32);
            let outer = arc(x - half, y - half, w + 2.0 * half, h + 2.0 * half, from, by);
            let mut inner = arc(x + half, y + half, (w - 2.0 * half).max(0.0), (h - 2.0 * half).max(0.0), from, by);
            inner.reverse();
            if by.abs() >= 360 * 64 {
                polygon(&mut out, &[outer, inner], FillRule::EVEN_ODD, area);
            } else {
                polygon(&mut out, &[[outer, inner].concat()], FillRule::WINDING, area);
            }
            self.paint(&t, &g, &distinct(out))?;
        }
        Ok(())
    }

    pub fn fill_poly(&mut self, r: FillPolyRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        let points = Self::points(&r.points, r.coordinate_mode == CoordMode::PREVIOUS);
        let outline: Vec<Point> = points.iter().map(|p| (p.0 as f64 + 0.5, p.1 as f64 + 0.5)).collect();
        let mut out = vec![];
        if outline.len() > 2 {
            polygon(&mut out, &[outline], g.rule, t.clip.bounds().moved(-t.x, -t.y));
        }
        self.paint(&t, &g, &out)
    }

    pub fn fill_rectangles(&mut self, r: PolyFillRectangleRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        self.paint(&t, &g, &r.rectangles.iter().map(rect).collect::<Vec<_>>())
    }

    pub fn fill_arcs(&mut self, r: PolyFillArcRequest) -> Res {
        let (t, g) = self.target_for(r.drawable, r.gc)?;
        for a in r.arcs.iter() {
            let (x, y, w, h) = (a.x as f64 + 0.5, a.y as f64 + 0.5, a.width as f64, a.height as f64);
            let outline = filled_arc(x, y, w, h, a.angle1 as i32, a.angle2 as i32, g.arc);
            let mut out = vec![];
            polygon(&mut out, &[outline], FillRule::EVEN_ODD, t.clip.bounds().moved(-t.x, -t.y));
            self.paint(&t, &g, &out)?;
        }
        Ok(())
    }

    // Images.

    /// Put an image that was read already.
    pub fn draw_image(&mut self, drawable: u32, gc: u32, mut image: Surface, x: i32, y: i32, bitmap: bool) -> Res {
        let (t, g) = self.target_for(drawable, gc)?;
        let depth = t.depth;
        if bitmap {
            let color = |p: u32| if p != 0 { g.foreground } else { g.background };
            image.pixels.iter_mut().for_each(|p| *p = color(*p) & depth_mask(depth));
            image.depth = depth;
        }
        if image.depth != depth {
            return Err(Fail(BAD_MATCH, drawable));
        }
        copy(&mut t.surface.borrow_mut(), &t.clip, &image, t.x + x, t.y + y, g.mode);
        self.drew(&t, &image.bounds().moved(t.x + x, t.y + y));
        Ok(())
    }

    pub fn put_image(&mut self, r: PutImageRequest) -> Res {
        let (w, h, left) = (r.width as usize, r.height as usize, r.left_pad as usize);
        let short = Fail(BAD_LENGTH, 0);
        let image = match r.format {
            ImageFormat::XY_BITMAP if r.depth == 1 => read_image(&r.data, w, h, left, 1).ok_or(short)?,
            ImageFormat::XY_PIXMAP if (1..=32).contains(&r.depth) => {
                // One bitmap for each plane, the highest first.
                let size = stride(w + left, 1) * h;
                if r.data.len() < size * r.depth as usize {
                    return Err(short);
                }
                let mut all = Surface::new(w as i32, h as i32, r.depth);
                for i in 0..r.depth as usize {
                    let plane =
                        r.data.get(size * i..).and_then(|d| read_image(d, w, h, left, 1)).ok_or(Fail(BAD_LENGTH, 0))?;
                    all.pixels.iter_mut().zip(plane.pixels).for_each(|(p, b)| *p = *p << 1 | b);
                }
                all
            }
            ImageFormat::Z_PIXMAP if left == 0 => {
                if self.drawable_depth(r.drawable)? != r.depth {
                    return Err(Fail(BAD_MATCH, r.drawable));
                }
                read_image(&r.data, w, h, 0, r.depth).ok_or(short)?
            }
            _ => return Err(Fail(BAD_MATCH, r.drawable)),
        };
        self.draw_image(r.drawable, r.gc, image, r.dst_x as i32, r.dst_y as i32, r.format == ImageFormat::XY_BITMAP)
    }

    /// Read pixels for an app.
    pub fn read_pixels(&self, c: u32, id: u32, area: Rect) -> Res<(Surface, u32)> {
        let depth = self.drawable_depth(id)?;
        let visual = self.windows.get(&id).map_or(0, |w| w.visual);
        if area.w() as usize * area.h() as usize > MAX_REQUEST as usize {
            return Err(Fail(BAD_ALLOC, 0));
        }
        let mut out = Surface::new(area.w(), area.h(), depth);
        // Nobody gets to see the screen this way.
        if id != ROOT {
            let (part, there) = self.source(c, id, area, true)?;
            let corner = there.bounds();
            copy(&mut out, &there, &part, corner.x0, corner.y0, Mode::COPY);
        }
        Ok((out, visual))
    }

    pub fn get_image(&mut self, c: u32, r: GetImageRequest) -> Res {
        let area = Rect::new(r.x as i32, r.y as i32, r.width as i32, r.height as i32);
        let outside = match self.windows.get(&r.drawable) {
            Some(_) if !self.is_visible(r.drawable) => true,
            Some(_) => false,
            None => {
                let p = self.pixmap(r.drawable).map_err(|_| Fail(BAD_DRAWABLE, r.drawable))?;
                let p = p.borrow();
                area.meet(&p.bounds()) != area
            }
        };
        if outside {
            return Err(Fail(BAD_MATCH, r.drawable));
        }
        let (image, visual) = self.read_pixels(c, r.drawable, area)?;
        let data = match r.format {
            ImageFormat::Z_PIXMAP => write_image(&image, r.plane_mask),
            _ => write_planes(&image, r.plane_mask),
        };
        self.reply(c, GetImageReply { depth: image.depth, sequence: 0, visual, data });
        Ok(())
    }

    // Text.

    fn text(&self, x: i32, y: i32, text: &[u16], out: &mut Vec<Rect>) {
        for (i, c) in text.iter().enumerate() {
            let left = x + i as i32 * font::WIDTH;
            for (j, row) in self.glyphs.get(*c).iter().enumerate() {
                let top = y - font::ASCENT + j as i32;
                runs((0..8).map(|b| row & 0x80 >> b != 0), |a, b| {
                    out.push(Rect { x0: left + a, y0: top, x1: left + b, y1: top + 1 })
                });
            }
        }
    }

    pub fn poly_text(&mut self, drawable: u32, gc: u32, x: i16, y: i16, items: &[u8], size: usize) -> Res {
        let (t, g) = self.target_for(drawable, gc)?;
        let (mut x, mut at, mut out) = (x as i32, 0, vec![]);
        // What is left at the end is padding.
        while let Some([n, delta]) = items.get(at..at + 2).map(|b| [b[0], b[1]]) {
            if n == 255 {
                // Another font, which would be the same one.
                at += 5;
                continue;
            }
            let bytes = n as usize * size;
            let Some(part) = items.get(at + 2..at + 2 + bytes) else { break };
            let text: Vec<u16> = match size {
                1 => part.iter().map(|b| *b as u16).collect(),
                _ => part.as_chunks().0.iter().map(|b| u16::from_be_bytes(*b)).collect(),
            };
            x += delta as i8 as i32;
            self.text(x, y as i32, &text, &mut out);
            x += n as i32 * font::WIDTH;
            at += 2 + bytes;
        }
        self.paint(&t, &g, &out)
    }

    pub fn image_text(&mut self, drawable: u32, gc: u32, x: i16, y: i16, text: &[u16]) -> Res {
        let (t, mut g) = self.target_for(drawable, gc)?;
        g.mode.function = GX::COPY;
        let (x, y) = (x as i32, y as i32);
        let line = Rect::new(x, y - font::ASCENT, text.len() as i32 * font::WIDTH, font::ASCENT + font::DESCENT);
        self.paint_with(&t, &g, &[line], g.background, FillStyle::SOLID)?;
        let mut out = vec![];
        self.text(x, y, text, &mut out);
        self.paint_with(&t, &g, &out, g.foreground, FillStyle::SOLID)
    }
}

type WirePoint = x11rb_protocol::protocol::xproto::Point;
use crate::surface::Point;

/// Without overlaps.
fn distinct(rects: Vec<Rect>) -> Vec<Rect> {
    if rects.len() < 2 {
        rects
    } else {
        by_rows(rects)
    }
}

/// Fast for the many small pieces that lines are made of.
fn by_rows(rects: Vec<Rect>) -> Vec<Rect> {
    let mut rows: std::collections::BTreeMap<i32, Vec<(i32, i32)>> = Default::default();
    for r in rects {
        // Lines can be far longer than anything that can be seen.
        for y in r.y0.max(-40_000)..r.y1.min(80_000) {
            rows.entry(y).or_default().push((r.x0, r.x1));
        }
    }
    let mut out = vec![];
    for (y, mut spans) in rows {
        spans.sort();
        let mut current = spans[0];
        for s in &spans[1..] {
            if s.0 <= current.1 {
                current.1 = current.1.max(s.1);
            } else {
                out.push(Rect { x0: current.0, y0: y, x1: current.1, y1: y + 1 });
                current = *s;
            }
        }
        out.push(Rect { x0: current.0, y0: y, x1: current.1, y1: y + 1 });
    }
    out
}

/// Cut a path into dashes. The pattern goes on around corners. Dashes outside
/// of the area may be left out.
fn dash(g: &Gc, path: &[(i32, i32)], area: Rect, mut each: impl FnMut(Vec<(i32, i32)>, bool)) {
    let total: u32 = g.dashes.iter().map(|d| *d as u32).sum();
    let mut left = (g.dash_offset % total.max(1)) as f64;
    let mut i = 0;
    while left >= g.dashes[i] as f64 {
        left -= g.dashes[i] as f64;
        i = (i + 1) % g.dashes.len();
    }
    let mut rest = g.dashes[i] as f64 - left;
    for l in path.windows(2) {
        let (a, b) = (l[0], l[1]);
        let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
        // Thin lines count pixels, wide ones the real length.
        let length = if g.line_width == 0 { dx.abs().max(dy.abs()) } else { dx.hypot(dy) };
        let point = |t: f64| {
            let part = if length > 0.0 { t / length } else { 0.0 };
            ((a.0 as f64 + dx * part).round() as i32, (a.1 as f64 + dy * part).round() as i32)
        };
        // The part that is near enough to be seen.
        let near = g.line_width as f64 + 2.0;
        let (mut first, mut last) = (0.0, length);
        for (at, by, low, high) in [(a.0, dx, area.x0, area.x1), (a.1, dy, area.y0, area.y1)] {
            let side = |v: f64| (v - at as f64) / by * length;
            let (p, q) = (side(low as f64 - near), side(high as f64 + near));
            if by != 0.0 {
                (first, last) = (p.min(q).max(first), p.max(q).min(last));
            } else if (at as f64) < low as f64 - near || at as f64 > high as f64 + near {
                last = 0.0;
            }
        }
        // Going on by the whole pattern changes nothing.
        let whole = |t: f64, to: f64| ((to - t) / total as f64).floor().max(0.0) * total as f64;
        let mut t = whole(0.0, if first < last { first } else { length });
        while t < length {
            if t > last {
                t += whole(t, length);
            }
            let end = (t + rest).min(length);
            if t <= last && end >= first {
                each(vec![point(t), point(end)], i % 2 == 0);
            }
            rest -= end - t;
            t = end;
            // A tiny rest could be too little to get on.
            if rest < 1e-6 {
                i = (i + 1) % g.dashes.len();
                rest = g.dashes[i] as f64;
            }
        }
    }
}
