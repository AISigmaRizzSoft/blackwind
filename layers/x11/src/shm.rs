// SPDX-License-Identifier: MIT
//! MIT-SHM: images in memory that an app shares with us, as a System V segment or as a file. Files also work for apps in
//! containers that keep them away from the segments of others, as Flatpak does.
use crate::region::Rect;
use crate::server::*;
use crate::surface::{bits_per_pixel, read_image, stride, write_image, write_planes};
use bwos::unix::{AppMemory, SystemVMemory};
use std::os::fd::{AsFd, OwnedFd};
use std::rc::Rc;
use x11rb_protocol::protocol::xproto::ImageFormat;
use x11rb_protocol::protocol::{shm, Request as R};

const BAD_SEGMENT: u8 = SHM.error;
/// Files that one app may have open with us this way.
const MAX_FILES: usize = 500;

/// Memory of an app. It may write there at any time, so what is read is a copy.
enum Segment {
    SystemV(Rc<SystemVMemory>),
    /// And whether we may write.
    File(Rc<AppMemory>, bool),
}

impl Segment {
    /// Fails if it doesn't have that many bytes there.
    fn read(&self, offset: u32, start: usize, length: usize) -> Res<Vec<u8>> {
        let bytes = match self {
            Segment::SystemV(m) => m.read(start, length),
            Segment::File(m, _) => m.read_bytes(start, length),
        };
        bytes.ok_or(Fail(BAD_VALUE, offset))
    }

    fn write(&self, id: u32, offset: u32, bytes: &[u8]) -> Res {
        let writable = match self {
            Segment::SystemV(m) => m.is_writable(),
            Segment::File(_, writable) => *writable,
        };
        if !writable {
            return Err(Fail(BAD_ACCESS, id));
        }
        let start = offset as usize;
        let done = match self {
            Segment::SystemV(m) => m.write(start, bytes),
            Segment::File(m, _) => m.write_bytes(start, bytes),
        };
        done.ok_or(Fail(BAD_VALUE, offset))
    }
}

impl Server {
    pub fn shared_image_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::ShmQueryVersion(_) => {
                let r = shm::QueryVersionReply {
                    // Drawing into it would go past us.
                    shared_pixmaps: false,
                    sequence: 0,
                    length: 0,
                    major_version: 1,
                    minor_version: 2,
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
            R::ShmAttachFd(r) => {
                self.check_file(c, r.shmseg)?;
                let memory = AppMemory::new(r.shm_fd).map_err(|_| Fail(BAD_ACCESS, r.shmseg))?;
                self.insert(c, r.shmseg, Thing::File(Rc::new(memory), !r.read_only))
            }
            R::ShmCreateSegment(r) => {
                self.check_file(c, r.shmseg)?;
                if r.size == 0 {
                    return Err(Fail(BAD_VALUE, 0));
                }
                let new = || -> std::io::Result<(AppMemory, OwnedFd)> {
                    let memory = AppMemory::create(r.size.into())?;
                    let theirs = memory.as_fd().try_clone_to_owned()?;
                    Ok((memory, theirs))
                };
                let (memory, theirs) = new().map_err(|_| Fail(BAD_ALLOC, r.shmseg))?;
                self.insert(c, r.shmseg, Thing::File(Rc::new(memory), !r.read_only))?;
                self.reply_with(c, vec![theirs], |n| vec![0; n]);
                Ok(())
            }
            R::ShmDetach(r) => self.free(r.shmseg, BAD_SEGMENT, |t| matches!(t, Thing::Memory(_) | Thing::File(..))),
            R::ShmPutImage(r) => self.put_shared_image(c, r),
            R::ShmGetImage(r) => self.get_shared_image(c, r),
            // As we say above. This is what X.org answers then.
            R::ShmCreatePixmap(r) => Err(Fail(BAD_IMPLEMENTATION, r.shmseg)),
            r => self.double_buffer_request(c, r),
        }
    }

    fn check_file(&self, c: u32, id: u32) -> Res {
        self.check_new(c, id)?;
        let files = self.things.iter().filter(|(o, t)| Self::owner(**o) == c && matches!(t, Thing::File(..)));
        if files.count() < MAX_FILES {
            Ok(())
        } else {
            Err(Fail(BAD_ALLOC, id))
        }
    }

    fn segment(&self, id: u32) -> Res<Segment> {
        match self.things.get(&id) {
            Some(Thing::Memory(m)) => Ok(Segment::SystemV(m.clone())),
            Some(Thing::File(m, writable)) => Ok(Segment::File(m.clone(), *writable)),
            _ => Err(Fail(BAD_SEGMENT, id)),
        }
    }

    fn put_shared_image(&mut self, c: u32, r: shm::PutImageRequest) -> Res {
        let memory = self.segment(r.shmseg)?;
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
        let data = memory.read(r.offset, start, line * part.h() as usize)?;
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
        let memory = self.segment(r.shmseg)?;
        let area = Rect::new(r.x as i32, r.y as i32, r.width as i32, r.height as i32);
        let (image, visual) = self.read_pixels(c, r.drawable, area)?;
        let data = match ImageFormat::from(r.format) {
            ImageFormat::Z_PIXMAP => write_image(&image, r.plane_mask),
            _ => write_planes(&image, r.plane_mask),
        };
        memory.write(r.shmseg, r.offset, &data)?;
        let size = data.len() as u32;
        self.reply(c, shm::GetImageReply { depth: image.depth, sequence: 0, length: 0, visual, size });
        Ok(())
    }
}
