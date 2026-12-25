// SPDX-License-Identifier: MIT
//! Extensions other than RENDER: long requests, images in shared memory,
//! regions, shapes, and what screens there are.
use crate::draw::bitmap_region;
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::{bits_per_pixel, read_image, stride, write_image, write_planes};
use bwos::unix::SystemVMemory;
use bwwm::monitors::Place;
use std::rc::Rc;
use x11rb_protocol::protocol::shape::{SK, SO};
use x11rb_protocol::protocol::xproto::{ClipOrdering, ImageFormat, Rectangle};
use x11rb_protocol::protocol::Request as R;
use x11rb_protocol::protocol::{
    bigreq, randr, render, res, shape, shm, xc_misc, xf86vidmode as vidmode, xfixes, xinerama,
};

/// More questions than this in one request make no sense.
const MAX_ASKED: usize = 256;
const BAD_SEGMENT: u8 = SHM.error;
const BAD_REGION: u8 = XFIXES.error;
const BAD_OUTPUT: u8 = RANDR.error;
const BAD_CRTC: u8 = RANDR.error + 1;
const BAD_MODE: u8 = RANDR.error + 2;
const BAD_PROVIDER: u8 = RANDR.error + 3;
/// The parts of the main monitor have these numbers, and others follow in steps.
const OUTPUT: u32 = 0x40;
const CRTC: u32 = 0x41;
const MODE: u32 = 0x42;
const STEP: u32 = 4;
/// Rectangles in a region that an app makes.
const MAX_PARTS: usize = 20_000;

fn rect(r: &Rectangle) -> Rect {
    Rect::new(r.x as i32, r.y as i32, r.width as i32, r.height as i32)
}

fn millimeters(pixels: u16) -> u32 {
    (pixels as f32 * 25.4 / 96.0).round() as u32
}

/// A monitor in the numbers of X11: place and size.
fn short((x, y, w, h): Place) -> (i16, i16, u16, u16) {
    (x as i16, y as i16, w as u16, h as u16)
}

fn output_name(monitor: usize) -> String {
    format!("BlackWind-{}", monitor + 1)
}

fn mode(monitor: usize, place: Place) -> randr::ModeInfo {
    let (_, _, width, height) = short(place);
    randr::ModeInfo {
        id: MODE + monitor as u32 * STEP,
        width,
        height,
        // Sixty times a second.
        dot_clock: width as u32 * height as u32 * 60,
        htotal: width,
        vtotal: height,
        name_len: format!("{width}x{height}").len() as u16,
        ..Default::default()
    }
}

fn rectangle(r: &Rect) -> Rectangle {
    let short = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32);
    let (x, y) = (short(r.x0), short(r.y0));
    let size = |v: i32| v.clamp(0, 65535) as u16;
    Rectangle { x: x as i16, y: y as i16, width: size(r.x1 - x), height: size(r.y1 - y) }
}

impl Server {
    pub fn region(&self, id: u32) -> Res<&Region> {
        match self.things.get(&id) {
            Some(Thing::Region(r)) => Ok(r),
            _ => Err(Fail(BAD_REGION, id)),
        }
    }

    fn check_region(r: Region) -> Res<Region> {
        // Moving one again and again shouldn't take it out of all numbers.
        let near = r.within(&Rect { x0: -100_000, y0: -100_000, x1: 100_000, y1: 100_000 });
        if near.rects().len() > MAX_PARTS {
            Err(Fail(BAD_ALLOC, 0))
        } else {
            Ok(near)
        }
    }

    fn set_region(&mut self, id: u32, new: Region) -> Res {
        self.region(id)?;
        self.things.insert(id, Thing::Region(Self::check_region(new)?));
        Ok(())
    }

    fn create_region(&mut self, c: u32, id: u32, new: Region) -> Res {
        self.insert(c, id, Thing::Region(Self::check_region(new)?))
    }

    pub fn region_of(rectangles: &[Rectangle]) -> Res<Region> {
        if rectangles.len() > MAX_PARTS {
            return Err(Fail(BAD_ALLOC, 0));
        }
        Ok(Region::of(rectangles.iter().map(rect)))
    }

    pub fn extension(&mut self, c: u32, request: R) -> Res {
        match request {
            R::BigreqEnable(_) => {
                self.clients.get_mut(&c).unwrap().long = true;
                let r = bigreq::EnableReply { sequence: 0, length: 0, maximum_request_length: MAX_REQUEST };
                self.reply(c, r);
                Ok(())
            }
            R::XcMiscGetVersion(_) => {
                let (server_major_version, server_minor_version) = (1, 1);
                let r = xc_misc::GetVersionReply { sequence: 0, length: 0, server_major_version, server_minor_version };
                self.reply(c, r);
                Ok(())
            }
            R::XcMiscGetXIDRange(_) => {
                let (start_id, count) = self.free_ids(c);
                self.reply(c, xc_misc::GetXIDRangeReply { sequence: 0, length: 0, start_id, count });
                Ok(())
            }
            R::XcMiscGetXIDList(r) => {
                let (start, count) = self.free_ids(c);
                let ids = (start..start + count.min(r.count)).collect();
                self.reply(c, xc_misc::GetXIDListReply { sequence: 0, length: 0, ids });
                Ok(())
            }

            R::ResQueryVersion(_) => {
                self.reply(c, res::QueryVersionReply { sequence: 0, length: 0, server_major: 1, server_minor: 2 });
                Ok(())
            }
            // Steam asks which program a window belongs to, and its library ends the
            // connection if there is nobody to ask.
            R::ResQueryClientIds(r) => {
                let ids = r.specs.iter().take(MAX_ASKED).flat_map(|s| self.client_ids(c, s)).collect();
                self.reply(c, res::QueryClientIdsReply { sequence: 0, length: 0, ids });
                Ok(())
            }
            R::ResQueryClients(_) => {
                let resource_mask = (1 << ID_BITS) - 1;
                let all = self.clients.keys().filter(|o| self.same_app(c, **o));
                let clients = all.map(|o| res::Client { resource_base: o << ID_BITS, resource_mask }).collect();
                self.reply(c, res::QueryClientsReply { sequence: 0, length: 0, clients });
                Ok(())
            }
            // How much an app uses is nobody's business, and ours to limit.
            R::ResQueryClientResources(r) => {
                self.known_client(r.xid)?;
                self.reply(c, res::QueryClientResourcesReply { sequence: 0, length: 0, types: vec![] });
                Ok(())
            }
            R::ResQueryClientPixmapBytes(r) => {
                self.known_client(r.xid)?;
                let r = res::QueryClientPixmapBytesReply { sequence: 0, length: 0, bytes: 0, bytes_overflow: 0 };
                self.reply(c, r);
                Ok(())
            }
            R::ResQueryResourceBytes(r) => {
                if r.client != 0 {
                    self.known_client(r.client)?;
                }
                self.reply(c, res::QueryResourceBytesReply { sequence: 0, length: 0, sizes: vec![] });
                Ok(())
            }

            R::ShmQueryVersion(_) => {
                let r = shm::QueryVersionReply {
                    // Drawing into it would go past us.
                    shared_pixmaps: false,
                    sequence: 0,
                    length: 0,
                    major_version: 1,
                    minor_version: 1,
                    uid: 0,
                    gid: 0,
                    pixmap_format: 2,
                };
                self.reply(c, r);
                Ok(())
            }
            R::ShmAttach(r) => {
                self.check_new(c, r.shmseg)?;
                let memory = SystemVMemory::attach(r.shmid as i32, !r.read_only);
                let memory = memory.map_err(|_| Fail(BAD_ACCESS, r.shmid))?;
                self.insert(c, r.shmseg, Thing::Memory(Rc::new(memory)))
            }
            R::ShmDetach(r) => self.free(r.shmseg, BAD_SEGMENT, |t| matches!(t, Thing::Memory(_))),
            R::ShmPutImage(r) => self.put_shared_image(c, r),
            R::ShmGetImage(r) => self.get_shared_image(c, r),
            // As we say above. This is what X.org answers then.
            R::ShmCreatePixmap(r) => Err(Fail(BAD_IMPLEMENTATION, r.shmseg)),

            R::XfixesQueryVersion(_) => {
                self.reply(c, xfixes::QueryVersionReply { sequence: 0, length: 0, major_version: 5, minor_version: 0 });
                Ok(())
            }
            R::XfixesSelectSelectionInput(r) => {
                self.window(r.window)?;
                self.check_atom(r.selection)?;
                let mask = u32::from(r.event_mask);
                self.selections.watchers.retain(|w| (w.0, w.1, w.2) != (c, r.window, r.selection));
                if mask != 0 && self.selections.watchers.iter().filter(|w| w.0 == c).count() < 1000 {
                    self.selections.watchers.push((c, r.window, r.selection, mask));
                }
                Ok(())
            }
            R::XfixesCreateRegion(r) => self.create_region(c, r.region, Self::region_of(&r.rectangles)?),
            R::XfixesCreateRegionFromBitmap(r) => {
                let new = bitmap_region(&self.pixmap(r.bitmap)?.borrow());
                self.create_region(c, r.region, new)
            }
            R::XfixesCreateRegionFromWindow(r) => {
                self.window(r.window)?;
                let new = self.shape_of(r.window, r.kind);
                self.create_region(c, r.region, new)
            }
            R::XfixesCreateRegionFromGC(r) => {
                let new = self.gc(r.gc)?.clip.clone().ok_or(Fail(BAD_MATCH, r.gc))?;
                self.create_region(c, r.region, new)
            }
            R::XfixesCreateRegionFromPicture(r) => {
                let new = self.picture(r.picture)?.clip.clone().ok_or(Fail(BAD_MATCH, r.picture))?;
                self.create_region(c, r.region, new)
            }
            R::XfixesDestroyRegion(r) => self.free(r.region, BAD_REGION, |t| matches!(t, Thing::Region(_))),
            R::XfixesSetRegion(r) => self.set_region(r.region, Self::region_of(&r.rectangles)?),
            R::XfixesCopyRegion(r) => self.set_region(r.destination, self.region(r.source)?.clone()),
            R::XfixesUnionRegion(r) => {
                let new = self.region(r.source1)?.clone().union(self.region(r.source2)?);
                self.set_region(r.destination, new)
            }
            R::XfixesIntersectRegion(r) => {
                let new = self.region(r.source1)?.meet(self.region(r.source2)?);
                self.set_region(r.destination, new)
            }
            R::XfixesSubtractRegion(r) => {
                let new = self.region(r.source1)?.clone().minus(self.region(r.source2)?);
                self.set_region(r.destination, new)
            }
            R::XfixesInvertRegion(r) => {
                let new = Region::from(rect(&r.bounds)).minus(self.region(r.source)?);
                self.set_region(r.destination, new)
            }
            R::XfixesTranslateRegion(r) => {
                let new = self.region(r.region)?.moved(r.dx as i32, r.dy as i32);
                self.set_region(r.region, new)
            }
            R::XfixesRegionExtents(r) => {
                let new = self.region(r.source)?.bounds().into();
                self.set_region(r.destination, new)
            }
            R::XfixesExpandRegion(r) => {
                let [left, right, top, bottom] = [r.left, r.right, r.top, r.bottom].map(|v| v as i32);
                let more = |q: &Rect| Rect { x0: q.x0 - left, y0: q.y0 - top, x1: q.x1 + right, y1: q.y1 + bottom };
                let new = Region::of(self.region(r.source)?.rects().iter().map(more));
                self.set_region(r.destination, new)
            }
            R::XfixesFetchRegion(r) => {
                let region = self.region(r.region)?;
                let extents = rectangle(&region.bounds());
                let rectangles = region.rects().iter().map(rectangle).collect();
                self.reply(c, xfixes::FetchRegionReply { sequence: 0, extents, rectangles });
                Ok(())
            }
            R::XfixesSetGCClipRegion(r) => {
                let clip = if r.region == 0 { None } else { Some(self.region(r.region)?.clone()) };
                self.gc_mut(r.gc)?.set_clip(clip, (r.x_origin as i32, r.y_origin as i32));
                Ok(())
            }
            R::XfixesSetPictureClipRegion(r) => {
                let clip = if r.region == 0 { None } else { Some(self.region(r.region)?.clone()) };
                self.set_picture_clip(r.picture, clip, r.x_origin as i32, r.y_origin as i32)
            }
            R::XfixesSetWindowShapeRegion(r) => {
                let new = if r.region == 0 { None } else { Some(self.region(r.region)?.clone()) };
                self.set_shape(r.dest, r.dest_kind, new.map(|n| n.moved(r.x_offset as i32, r.y_offset as i32)))
            }
            R::XfixesGetCursorName(_) => {
                self.reply(c, xfixes::GetCursorNameReply { sequence: 0, length: 0, atom: 0, name: vec![] });
                Ok(())
            }
            R::XfixesGetCursorImage(_) => {
                self.send_cursor(c, false);
                Ok(())
            }
            R::XfixesGetCursorImageAndName(_) => {
                self.send_cursor(c, true);
                Ok(())
            }
            R::XfixesSetCursorName(r) => self.name_cursor(r.cursor, &r.name),
            R::XfixesChangeCursor(r) => self.change_cursor(r.source, r.destination),
            R::XfixesHideCursor(r) => {
                self.window(r.window)?;
                self.hide_pointer(c, true);
                Ok(())
            }
            R::XfixesShowCursor(r) => {
                self.window(r.window)?;
                self.hide_pointer(c, false);
                Ok(())
            }
            // We change none by name, and nobody needs to know when the pointer
            // looks different.
            R::XfixesChangeSaveSet(_)
            | R::XfixesSelectCursorInput(_)
            | R::XfixesChangeCursorByName(_)
            | R::XfixesCreatePointerBarrier(_)
            | R::XfixesDeletePointerBarrier(_) => Ok(()),

            R::ShapeQueryVersion(_) => {
                self.reply(c, shape::QueryVersionReply { sequence: 0, length: 0, major_version: 1, minor_version: 1 });
                Ok(())
            }
            R::ShapeRectangles(r) => {
                let new = Self::region_of(&r.rectangles)?.moved(r.x_offset as i32, r.y_offset as i32);
                self.combine_shape(r.destination_window, r.destination_kind, r.operation, Some(new))
            }
            R::ShapeMask(r) => {
                let new = match r.source_bitmap {
                    0 => None,
                    m => Some(bitmap_region(&self.pixmap(m)?.borrow()).moved(r.x_offset as i32, r.y_offset as i32)),
                };
                self.combine_shape(r.destination_window, r.destination_kind, r.operation, new)
            }
            R::ShapeCombine(r) => {
                self.window(r.source_window)?;
                let new = self.shape_of(r.source_window, r.source_kind).moved(r.x_offset as i32, r.y_offset as i32);
                self.combine_shape(r.destination_window, r.destination_kind, r.operation, Some(new))
            }
            R::ShapeOffset(r) => {
                self.window(r.destination_window)?;
                match self.own_shape(r.destination_window, r.destination_kind) {
                    Some(old) => {
                        let new = old.moved(r.x_offset as i32, r.y_offset as i32);
                        self.set_shape(r.destination_window, r.destination_kind, Some(new))
                    }
                    None => Ok(()),
                }
            }
            R::ShapeQueryExtents(r) => {
                let w = self.window(r.destination_window)?;
                let (bounding_shaped, clip_shaped) = (w.shape.is_some(), w.clip_shape.is_some());
                let bounds = |kind| rectangle(&self.shape_of(r.destination_window, kind).bounds());
                let (b, k) = (bounds(SK::BOUNDING), bounds(SK::CLIP));
                let r = shape::QueryExtentsReply {
                    sequence: 0,
                    length: 0,
                    bounding_shaped,
                    clip_shaped,
                    bounding_shape_extents_x: b.x,
                    bounding_shape_extents_y: b.y,
                    bounding_shape_extents_width: b.width,
                    bounding_shape_extents_height: b.height,
                    clip_shape_extents_x: k.x,
                    clip_shape_extents_y: k.y,
                    clip_shape_extents_width: k.width,
                    clip_shape_extents_height: k.height,
                };
                self.reply(c, r);
                Ok(())
            }
            R::ShapeSelectInput(r) => {
                let w = self.window_mut(r.destination_window)?;
                w.shape_watchers.retain(|x| *x != c);
                if r.enable {
                    w.shape_watchers.push(c);
                }
                Ok(())
            }
            R::ShapeInputSelected(r) => {
                let enabled = self.window(r.destination_window)?.shape_watchers.contains(&c);
                self.reply(c, shape::InputSelectedReply { enabled, sequence: 0, length: 0 });
                Ok(())
            }
            R::ShapeGetRectangles(r) => {
                self.window(r.window)?;
                let rectangles = self.shape_of(r.window, r.source_kind).rects().iter().map(rectangle).collect();
                let ordering = ClipOrdering::YX_BANDED;
                self.reply(c, shape::GetRectanglesReply { ordering, sequence: 0, length: 0, rectangles });
                Ok(())
            }
            r => self.screens(c, r),
        }
    }

    /// The longest run of numbers that an app doesn't use.
    fn free_ids(&self, c: u32) -> (u32, u32) {
        let start = c << ID_BITS;
        let all = self.things.keys().chain(self.windows.keys()).copied();
        let mut used: Vec<u32> = all.filter(|id| Self::owner(*id) == c).collect();
        used.sort();
        used.push(start + (1 << ID_BITS));
        let (mut best, mut next) = ((0, 0), start + 1);
        for id in used {
            if id > next && id - next > best.1 {
                best = (next, id - next);
            }
            next = next.max(id + 1);
        }
        best
    }

    // Images in shared memory.

    fn memory(&self, id: u32) -> Res<Rc<SystemVMemory>> {
        match self.things.get(&id) {
            Some(Thing::Memory(m)) => Ok(m.clone()),
            _ => Err(Fail(BAD_SEGMENT, id)),
        }
    }

    fn known_client(&self, id: u32) -> Res {
        self.clients.get(&Self::owner(id)).map(drop).ok_or(Fail(BAD_VALUE, id))
    }

    /// Who has made something, or for 0, all processes of the same app.
    fn client_ids(&self, c: u32, asked: &res::ClientIdSpec) -> Vec<res::ClientIdValue> {
        let owner = Self::owner(asked.client);
        let all = self.clients.iter();
        let wanted = all.filter(|(o, _)| if asked.client == 0 { self.same_app(c, **o) } else { **o == owner });
        let mask = u32::from(asked.mask);
        let kinds = [(res::ClientIdMask::CLIENT_XID, false), (res::ClientIdMask::LOCAL_CLIENT_PID, true)];
        let kinds = kinds.into_iter().filter(|k| mask == 0 || mask & u32::from(k.0) != 0);
        let one = |(o, client): (&u32, &crate::client::Client)| {
            let (client, process) = (o << ID_BITS, client.process);
            kinds.clone().map(move |(mask, number)| res::ClientIdValue {
                spec: res::ClientIdSpec { client, mask },
                value: if number { vec![process] } else { vec![] },
            })
        };
        wanted.flat_map(one).collect()
    }

    fn put_shared_image(&mut self, c: u32, r: shm::PutImageRequest) -> Res {
        let memory = self.memory(r.shmseg)?;
        let format = ImageFormat::from(r.format);
        let bitmap = format == ImageFormat::XY_BITMAP;
        // Others split images into planes for this, which nobody asks for.
        if format == ImageFormat::XY_PIXMAP && r.depth != 1 || bitmap && r.depth != 1 {
            return Err(Fail(BAD_MATCH, r.drawable));
        }
        let (w, h) = (r.total_width as usize, r.total_height as usize);
        let part = Rect::new(r.src_x as i32, r.src_y as i32, r.src_width as i32, r.src_height as i32);
        if part.x1 > w as i32 || part.y1 > h as i32 {
            return Err(Fail(BAD_VALUE, r.src_width as u32));
        }
        // Only the lines that are used.
        let line = stride(w, bits_per_pixel(r.depth));
        let start = r.offset as usize + line * part.y0 as usize;
        let data = memory.read(start, line * part.h() as usize).ok_or(Fail(BAD_ACCESS, r.shmseg))?;
        let image = read_image(&data, w, part.h() as usize, 0, r.depth).ok_or(Fail(BAD_LENGTH, 0))?;
        let image = image.part(Rect { y0: 0, y1: part.h(), ..part });
        self.draw_image(r.drawable, r.gc, image, r.dst_x as i32, r.dst_y as i32, bitmap)?;
        if r.send_event {
            let e = shm::CompletionEvent {
                response_type: SHM.event,
                sequence: 0,
                drawable: r.drawable,
                minor_event: shm::PUT_IMAGE_REQUEST as u16,
                major_event: SHM.major,
                shmseg: r.shmseg,
                offset: r.offset,
            };
            self.event(c, e);
        }
        Ok(())
    }

    fn get_shared_image(&mut self, c: u32, r: shm::GetImageRequest) -> Res {
        let memory = self.memory(r.shmseg)?;
        let area = Rect::new(r.x as i32, r.y as i32, r.width as i32, r.height as i32);
        let (image, visual) = self.read_pixels(c, r.drawable, area)?;
        let data = match ImageFormat::from(r.format) {
            ImageFormat::Z_PIXMAP => write_image(&image, r.plane_mask),
            _ => write_planes(&image, r.plane_mask),
        };
        memory.write(r.offset as usize, &data).ok_or(Fail(BAD_ACCESS, r.shmseg))?;
        let size = data.len() as u32;
        self.reply(c, shm::GetImageReply { depth: image.depth, sequence: 0, length: 0, visual, size });
        Ok(())
    }

    // Shapes.

    fn own_shape(&self, id: u32, kind: SK) -> Option<Region> {
        let w = &self.windows[&id];
        match kind {
            SK::BOUNDING => &w.shape,
            SK::CLIP => &w.clip_shape,
            _ => &w.input_shape,
        }
        .clone()
    }

    /// The shape, or what it is without one.
    fn shape_of(&self, id: u32, kind: SK) -> Region {
        let w = &self.windows[&id];
        let b = if kind == SK::CLIP { 0 } else { w.border };
        self.own_shape(id, kind).unwrap_or_else(|| Rect::new(-b, -b, w.w + 2 * b, w.h + 2 * b).into())
    }

    fn combine_shape(&mut self, id: u32, kind: SK, how: SO, with: Option<Region>) -> Res {
        self.window(id)?;
        let Some(with) = with else {
            // Without a shape there is nothing to combine.
            return if how == SO::SET { self.set_shape(id, kind, None) } else { Ok(()) };
        };
        let old = self.shape_of(id, kind);
        let new = match how {
            SO::SET => with,
            SO::UNION => old.union(&with),
            SO::INTERSECT => old.meet(&with),
            SO::SUBTRACT => old.minus(&with),
            SO::INVERT => with.minus(&old),
            _ => return Err(Fail(BAD_VALUE, u8::from(how) as u32)),
        };
        self.set_shape(id, kind, Some(new))
    }

    fn set_shape(&mut self, id: u32, kind: SK, new: Option<Region>) -> Res {
        self.window(id)?;
        if id == ROOT {
            return Err(Fail(BAD_ACCESS, id));
        }
        let new = new.map(Self::check_region).transpose()?;
        let top = self.top_of(id).unwrap_or(id);
        let shaped = new.is_some();
        self.rearrange(top, |s| {
            let w = s.windows.get_mut(&id).unwrap();
            *match kind {
                SK::BOUNDING => &mut w.shape,
                SK::CLIP => &mut w.clip_shape,
                _ => &mut w.input_shape,
            } = new;
        });
        let extents = rectangle(&self.shape_of(id, kind).bounds());
        let e = shape::NotifyEvent {
            response_type: SHAPE.event,
            shape_kind: kind,
            sequence: 0,
            affected_window: id,
            extents_x: extents.x,
            extents_y: extents.y,
            extents_width: extents.width,
            extents_height: extents.height,
            server_time: self.time(),
            shaped,
        };
        self.windows[&id].shape_watchers.clone().into_iter().for_each(|c| self.event(c, e));
        Ok(())
    }

    // Screens.

    /// Which monitor this is a part of.
    fn monitor(&self, id: u32, first: u32, error: u8) -> Result<usize, Fail> {
        let from = id.checked_sub(first).filter(|n| n % STEP == 0).map(|n| (n / STEP) as usize);
        from.filter(|n| *n < self.monitors.all().len()).ok_or(Fail(error, id))
    }

    fn check_crtc(&self, id: u32) -> Res {
        self.monitor(id, CRTC, BAD_CRTC).map(drop)
    }

    fn screens(&mut self, c: u32, request: R) -> Res {
        let time = 1;
        let (w, h) = (self.screen.0 as u16, self.screen.1 as u16);
        let places: Vec<Place> = self.monitors.all().iter().map(|m| m.place()).collect();
        let numbers = |first: u32| (0..places.len() as u32).map(|i| first + i * STEP).collect::<Vec<_>>();
        let mm = millimeters;
        match request {
            R::RandrQueryVersion(_) => {
                self.reply(c, randr::QueryVersionReply { sequence: 0, length: 0, major_version: 1, minor_version: 5 });
            }
            R::RandrSelectInput(r) => {
                self.window(r.window)?;
                self.screen_watchers.retain(|x| *x != (c, r.window));
                if u16::from(r.enable) != 0 && self.screen_watchers.len() < 10_000 {
                    self.screen_watchers.push((c, r.window));
                }
            }
            R::RandrGetScreenSizeRange(_) => {
                let (min_width, min_height, max_width, max_height) = (w, h, w, h);
                let r = randr::GetScreenSizeRangeReply {
                    sequence: 0,
                    length: 0,
                    min_width,
                    min_height,
                    max_width,
                    max_height,
                };
                self.reply(c, r);
            }
            R::RandrGetScreenInfo(_) => {
                let size = randr::ScreenSize { width: w, height: h, mwidth: mm(w) as u16, mheight: mm(h) as u16 };
                let r = randr::GetScreenInfoReply {
                    rotations: randr::Rotation::ROTATE0,
                    sequence: 0,
                    length: 0,
                    root: ROOT,
                    timestamp: time,
                    config_timestamp: time,
                    size_id: 0,
                    rotation: randr::Rotation::ROTATE0,
                    rate: 60,
                    n_info: 2,
                    sizes: vec![size],
                    rates: vec![randr::RefreshRates { rates: vec![60] }],
                };
                self.reply(c, r);
            }
            R::RandrGetScreenResources(_) | R::RandrGetScreenResourcesCurrent(_) => {
                let r = randr::GetScreenResourcesReply {
                    sequence: 0,
                    length: 0,
                    timestamp: time,
                    config_timestamp: time,
                    crtcs: numbers(CRTC),
                    outputs: numbers(OUTPUT),
                    modes: places.iter().enumerate().map(|(i, p)| mode(i, *p)).collect(),
                    names: places.iter().flat_map(|p| format!("{}x{}", p.2, p.3).into_bytes()).collect(),
                };
                self.reply(c, r);
            }
            R::RandrGetOutputInfo(r) => {
                let i = self.monitor(r.output, OUTPUT, BAD_OUTPUT)?;
                let (_, _, w, h) = short(places[i]);
                let r = randr::GetOutputInfoReply {
                    status: randr::SetConfig::SUCCESS,
                    sequence: 0,
                    length: 0,
                    timestamp: time,
                    crtc: CRTC + i as u32 * STEP,
                    mm_width: mm(w),
                    mm_height: mm(h),
                    connection: randr::Connection::CONNECTED,
                    subpixel_order: render::SubPixel::UNKNOWN,
                    num_preferred: 1,
                    crtcs: vec![CRTC + i as u32 * STEP],
                    modes: vec![MODE + i as u32 * STEP],
                    clones: vec![],
                    name: output_name(i).into(),
                };
                self.reply(c, r);
            }
            R::RandrListOutputProperties(_) => {
                self.reply(c, randr::ListOutputPropertiesReply { sequence: 0, length: 0, atoms: vec![] });
            }
            R::RandrGetOutputProperty(_) => {
                self.reply(c, randr::GetOutputPropertyReply::default());
            }
            R::RandrGetCrtcInfo(r) => {
                let i = self.monitor(r.crtc, CRTC, BAD_CRTC)?;
                let (x, y, width, height) = short(places[i]);
                let output = OUTPUT + i as u32 * STEP;
                let r = randr::GetCrtcInfoReply {
                    status: randr::SetConfig::SUCCESS,
                    sequence: 0,
                    length: 0,
                    timestamp: time,
                    x,
                    y,
                    width,
                    height,
                    mode: MODE + i as u32 * STEP,
                    rotation: randr::Rotation::ROTATE0,
                    rotations: randr::Rotation::ROTATE0,
                    outputs: vec![output],
                    possible: vec![output],
                };
                self.reply(c, r);
            }
            R::RandrGetCrtcGammaSize(_) => {
                self.reply(c, randr::GetCrtcGammaSizeReply { sequence: 0, length: 0, size: 0 });
            }
            R::RandrGetOutputPrimary(_) => {
                self.reply(c, randr::GetOutputPrimaryReply { sequence: 0, length: 0, output: OUTPUT });
            }
            R::RandrGetProviders(_) => {
                self.reply(c, randr::GetProvidersReply { sequence: 0, length: 0, timestamp: time, providers: vec![] });
            }
            R::RandrGetMonitors(_) => {
                let mut one = |(i, p): (usize, &Place)| {
                    let (x, y, width, height) = short(*p);
                    randr::MonitorInfo {
                        name: self.atom(&output_name(i)),
                        primary: i == 0,
                        automatic: true,
                        x,
                        y,
                        width,
                        height,
                        width_in_millimeters: mm(width),
                        height_in_millimeters: mm(height),
                        outputs: vec![OUTPUT + i as u32 * STEP],
                    }
                };
                let monitors: Vec<_> = places.iter().enumerate().map(&mut one).collect();
                let n_outputs = monitors.len() as u32;
                self.reply(c, randr::GetMonitorsReply { sequence: 0, length: 0, timestamp: time, n_outputs, monitors });
            }
            // The screen isn't theirs to change. Many apps don't expect errors, so
            // they get a proper no, and a yes for what is so already.
            R::RandrSetScreenConfig(r) => {
                let same = r.size_id == 0 && u16::from(r.rotation) == 1 && matches!(r.rate, 0 | 60);
                let r = randr::SetScreenConfigReply {
                    status: if same { randr::SetConfig::SUCCESS } else { randr::SetConfig::FAILED },
                    sequence: 0,
                    length: 0,
                    new_timestamp: time,
                    config_timestamp: time,
                    root: ROOT,
                    subpixel_order: render::SubPixel::UNKNOWN,
                };
                self.reply(c, r);
            }
            R::RandrSetCrtcConfig(r) => {
                let i = self.monitor(r.crtc, CRTC, BAD_CRTC)?;
                let (more, (x, y, ..)) = (i as u32 * STEP, short(places[i]));
                let same = (r.mode, r.x, r.y, u16::from(r.rotation)) == (MODE + more, x, y, 1)
                    && r.outputs[..] == [OUTPUT + more];
                let status = if same { randr::SetConfig::SUCCESS } else { randr::SetConfig::FAILED };
                self.reply(c, randr::SetCrtcConfigReply { status, sequence: 0, length: 0, timestamp: time });
            }
            R::RandrSetPanning(r) => {
                self.check_crtc(r.crtc)?;
                let status = randr::SetConfig::FAILED;
                self.reply(c, randr::SetPanningReply { status, sequence: 0, length: 0, timestamp: time });
            }
            R::RandrSetScreenSize(_) | R::RandrSetOutputPrimary(_) => {}
            R::RandrSetCrtcTransform(r) => self.check_crtc(r.crtc)?,
            R::RandrSetCrtcGamma(r) => self.check_crtc(r.crtc)?,
            R::RandrCreateMode(_)
            | R::RandrConfigureOutputProperty(_)
            | R::RandrChangeOutputProperty(_)
            | R::RandrDeleteOutputProperty(_)
            | R::RandrSetMonitor(_)
            | R::RandrDeleteMonitor(_) => return Err(Fail(BAD_ACCESS, 0)),
            R::RandrDestroyMode(randr::DestroyModeRequest { mode })
            | R::RandrAddOutputMode(randr::AddOutputModeRequest { mode, .. })
            | R::RandrDeleteOutputMode(randr::DeleteOutputModeRequest { mode, .. }) => {
                self.monitor(mode, MODE, BAD_MODE)?;
                return Err(Fail(BAD_ACCESS, mode));
            }

            // Pixels go to the screen as they are.
            R::RandrGetCrtcTransform(r) => {
                self.check_crtc(r.crtc)?;
                let one = 1 << 16;
                let same = render::Transform { matrix11: one, matrix22: one, matrix33: one, ..Default::default() };
                let r = randr::GetCrtcTransformReply {
                    pending_transform: same,
                    current_transform: same,
                    ..Default::default()
                };
                self.reply(c, r);
            }
            R::RandrGetCrtcGamma(r) => {
                self.check_crtc(r.crtc)?;
                self.reply(c, randr::GetCrtcGammaReply::default());
            }
            R::RandrGetPanning(r) => {
                self.check_crtc(r.crtc)?;
                self.reply(c, randr::GetPanningReply { timestamp: time, ..Default::default() });
            }
            R::RandrQueryOutputProperty(r) => return Err(Fail(BAD_NAME, r.property)),

            // There are no providers.
            R::RandrGetProviderInfo(randr::GetProviderInfoRequest { provider, .. })
            | R::RandrSetProviderOffloadSink(randr::SetProviderOffloadSinkRequest { provider, .. })
            | R::RandrSetProviderOutputSource(randr::SetProviderOutputSourceRequest { provider, .. })
            | R::RandrListProviderProperties(randr::ListProviderPropertiesRequest { provider })
            | R::RandrQueryProviderProperty(randr::QueryProviderPropertyRequest { provider, .. })
            | R::RandrDeleteProviderProperty(randr::DeleteProviderPropertyRequest { provider, .. })
            | R::RandrGetProviderProperty(randr::GetProviderPropertyRequest { provider, .. }) => {
                return Err(Fail(BAD_PROVIDER, provider));
            }
            R::RandrConfigureProviderProperty(r) => return Err(Fail(BAD_PROVIDER, r.provider)),
            R::RandrChangeProviderProperty(r) => return Err(Fail(BAD_PROVIDER, r.provider)),

            // What there was before that.
            R::XineramaQueryVersion(_) => {
                self.reply(c, xinerama::QueryVersionReply { sequence: 0, length: 0, major: 1, minor: 1 });
            }
            R::XineramaIsActive(_) => {
                self.reply(c, xinerama::IsActiveReply { sequence: 0, length: 0, state: (places.len() > 1) as u32 });
            }
            R::XineramaGetState(r) => {
                self.window(r.window)?;
                let state = (places.len() > 1) as u8;
                self.reply(c, xinerama::GetStateReply { state, sequence: 0, length: 0, window: r.window });
            }
            R::XineramaGetScreenCount(r) => {
                self.window(r.window)?;
                let screen_count = places.len() as u8;
                self.reply(c, xinerama::GetScreenCountReply { screen_count, sequence: 0, length: 0, window: r.window });
            }
            R::XineramaGetScreenSize(r) => {
                self.window(r.window)?;
                let place = places.get(r.screen as usize).ok_or(Fail(BAD_MATCH, r.screen))?;
                let (width, height) = (place.2 as u32, place.3 as u32);
                let (window, screen) = (r.window, r.screen);
                self.reply(c, xinerama::GetScreenSizeReply { sequence: 0, length: 0, width, height, window, screen });
            }
            // Apps take the first one for the main one.
            R::XineramaQueryScreens(_) => {
                let one = |p: &Place| {
                    let (x_org, y_org, width, height) = short(*p);
                    xinerama::ScreenInfo { x_org, y_org, width, height }
                };
                let screen_info = places.iter().filter(|_| places.len() > 1).map(one).collect();
                self.reply(c, xinerama::QueryScreensReply { sequence: 0, length: 0, screen_info });
            }
            r => return self.video_mode(c, r),
        }
        Ok(())
    }

    /// What there was before RANDR. Mesa still asks this for the refresh rate,
    /// and Chromium asks Mesa for each picture.
    fn video_mode(&mut self, c: u32, request: R) -> Res {
        // It knows only one monitor.
        let (_, _, w, h) = short(self.monitors.main().place());
        // Sixty times a second, without a rest: the clock counts thousands.
        let htotal = w.next_multiple_of(50);
        let dotclock = (htotal as u32 * h as u32 * 60).div_ceil(1000);
        let (sequence, length) = (0, 0);
        let same = |width: u16, height: u16| {
            if (width, height) == (w, h) {
                Ok(())
            } else {
                Err(Fail(VIDMODE.error + vidmode::MODE_UNSUITABLE_ERROR, 0))
            }
        };
        match request {
            R::Xf86vidmodeQueryVersion(_) => {
                self.reply(c, vidmode::QueryVersionReply { sequence, length, major_version: 2, minor_version: 2 });
            }
            R::Xf86vidmodeGetModeLine(_) => {
                let r = vidmode::GetModeLineReply {
                    sequence,
                    length,
                    dotclock,
                    hdisplay: w,
                    hsyncstart: w,
                    hsyncend: w,
                    htotal,
                    hskew: 0,
                    vdisplay: h,
                    vsyncstart: h,
                    vsyncend: h,
                    vtotal: h,
                    flags: Default::default(),
                    private: vec![],
                };
                self.reply(c, r);
            }
            R::Xf86vidmodeGetAllModeLines(_) => {
                let mode = vidmode::ModeInfo {
                    dotclock,
                    hdisplay: w,
                    hsyncstart: w,
                    hsyncend: w,
                    htotal,
                    vdisplay: h,
                    vsyncstart: h,
                    vsyncend: h,
                    vtotal: h,
                    ..Default::default()
                };
                self.reply(c, vidmode::GetAllModeLinesReply { sequence, length, modeinfo: vec![mode] });
            }
            R::Xf86vidmodeValidateModeLine(r) => {
                let status = if same(r.hdisplay, r.vdisplay).is_ok() { 0 } else { 1 };
                self.reply(c, vidmode::ValidateModeLineReply { sequence, length, status });
            }
            // The one that there is.
            R::Xf86vidmodeSwitchToMode(r) => same(r.hdisplay, r.vdisplay)?,
            R::Xf86vidmodeGetMonitor(_) => {
                let r = vidmode::GetMonitorReply {
                    sequence,
                    length,
                    hsync: vec![],
                    vsync: vec![],
                    vendor: b"BlackWind".to_vec(),
                    alignment_pad: vec![0; 3],
                    model: b"Screen".to_vec(),
                };
                self.reply(c, r);
            }
            R::Xf86vidmodeGetViewPort(_) => {
                self.reply(c, vidmode::GetViewPortReply { sequence, length, x: 0, y: 0 });
            }
            R::Xf86vidmodeGetDotClocks(_) => {
                let flags = vidmode::ClockFlag::PROGRAMABLE;
                let r = vidmode::GetDotClocksReply { sequence, length, flags, clocks: 0, maxclocks: 0, clock: vec![] };
                self.reply(c, r);
            }
            // In parts of ten thousand.
            R::Xf86vidmodeGetGamma(_) => {
                let (red, green, blue) = (10_000, 10_000, 10_000);
                self.reply(c, vidmode::GetGammaReply { sequence, length, red, green, blue });
            }
            // No curves of its own for each app.
            R::Xf86vidmodeGetGammaRampSize(_) => {
                self.reply(c, vidmode::GetGammaRampSizeReply { sequence, length, size: 0 });
            }
            R::Xf86vidmodeGetPermissions(_) => {
                let permissions = vidmode::Permission::READ;
                self.reply(c, vidmode::GetPermissionsReply { sequence, length, permissions });
            }
            R::Xf86vidmodeSetClientVersion(_) | R::Xf86vidmodeLockModeSwitch(_) | R::Xf86vidmodeSetViewPort(_) => {}
            R::Xf86vidmodeModModeLine(_)
            | R::Xf86vidmodeSwitchMode(_)
            | R::Xf86vidmodeAddModeLine(_)
            | R::Xf86vidmodeDeleteModeLine(_)
            | R::Xf86vidmodeSetGamma(_)
            | R::Xf86vidmodeGetGammaRamp(_)
            | R::Xf86vidmodeSetGammaRamp(_) => {
                return Err(Fail(VIDMODE.error + vidmode::EXTENSION_DISABLED_ERROR, 0));
            }
            r => return self.render(c, r),
        }
        Ok(())
    }

    pub fn screen_changed(&mut self) {
        let (w, h) = (self.screen.0 as u16, self.screen.1 as u16);
        let mm = |p: u16| millimeters(p) as u16;
        let time = self.time();
        for (c, window) in self.screen_watchers.clone() {
            let e = randr::ScreenChangeNotifyEvent {
                response_type: RANDR.event,
                rotation: randr::Rotation::ROTATE0,
                sequence: 0,
                timestamp: time,
                config_timestamp: time,
                root: ROOT,
                request_window: window,
                size_id: 0,
                subpixel_order: render::SubPixel::UNKNOWN,
                width: w,
                height: h,
                mwidth: mm(w),
                mheight: mm(h),
            };
            self.event(c, e);
        }
    }
}
