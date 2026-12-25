// SPDX-License-Identifier: MIT
//! Pictures of the screen for other programs. The user is asked every time, and
//! sees what the program would get. The picture is from before the question, so
//! the question isn't on it, and what shows can't change until the answer.
use crate::panels::Area;
use crate::{number, soft, Desktop, GAP};
use bw_app::{map, Action, Align, Id, Image, Key, Level, Shell};
use bwos::{Access, SharedMemory};
use std::collections::VecDeque;
use std::io::{BufWriter, Error, Result};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The preview is at most this large.
const PREVIEW: (i32, i32) = (720, 400);
/// The user has to have seen the question to say yes.
const TOO_FAST: Duration = Duration::from_millis(400);
/// In pixels of the preview. Anything less was a click.
const MIN_DRAG: f32 = 6.0;
/// Programs get a file. Older ones are deleted, in case they didn't do that.
const KEEP: usize = 8;
/// How often to look whether files are ready.
const LOOK: Duration = Duration::from_millis(10);

/// Who asked, and what they call it.
type Asker = (String, i64);

struct Shot {
    window: u32,
    asker: Asker,
    whole: Image,
    small: Image,
    /// How many pixels are one of the preview.
    scale: f32,
    /// Holds the preview.
    view: Id,
    /// The part that the user wants. None for everything.
    part: Option<Area>,
    /// Whether they can choose one.
    choose: bool,
    /// Where the button went down on the window, and whether it moved since.
    start: (f32, f32),
    dragged: bool,
    all: Id,
    deny: Id,
    allow: Id,
    since: Instant,
}

#[derive(Default)]
pub struct Shots {
    open: Option<Shot>,
    saving: Vec<(Asker, JoinHandle<Result<PathBuf>>)>,
    saved: VecDeque<PathBuf>,
    count: u32,
}

impl Shots {
    /// When to look again, if there is something to wait for.
    pub fn due(&self) -> Option<Instant> {
        (!self.saving.is_empty()).then(|| Instant::now() + LOOK)
    }

    pub fn window(&self) -> Option<u32> {
        self.open.as_ref().map(|s| s.window)
    }
}

/// What is outside of the part gets darker.
fn mark(small: &Image, part: Option<Area>, scale: f32) -> Image {
    let Some(p) = part else { return small.clone() };
    let at = |v: i32| (v as f32 / scale).round() as i32;
    let inner = Area { x: at(p.x), y: at(p.y), w: at(p.w).max(1), h: at(p.h).max(1) };
    let w = small.width();
    let one = |(i, p): (usize, &u32)| {
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        match (inner.has(x, y, 0), inner.has(x, y, 1)) {
            (true, _) => *p,
            (_, true) => 0xffff_ffff,
            _ => 0xff00_0000 | (p >> 2 & 0x3f_3f3f),
        }
    };
    Image::new(w, small.height(), small.pixels().iter().enumerate().map(one).collect()).expect("it has the same size")
}

/// The pixels of this part, as bytes.
fn cut(whole: &Image, part: Option<Area>) -> (u32, u32, Vec<u8>) {
    let (w, h) = (whole.width(), whole.height());
    let p = part.unwrap_or(Area { x: 0, y: 0, w: w as i32, h: h as i32 });
    let rows = whole.pixels().chunks(w).skip(p.y as usize).take(p.h as usize);
    let pixels = rows.flat_map(|r| &r[p.x as usize..p.right() as usize]);
    (p.w as u32, p.h as u32, pixels.flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect())
}

fn save((w, h, bytes): (u32, u32, Vec<u8>), path: PathBuf) -> Result<PathBuf> {
    let mut e = png::Encoder::new(BufWriter::new(std::fs::File::create(&path)?), w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_compression(png::Compression::Fast);
    let written = e.write_header().and_then(|mut w| {
        w.write_image_data(&bytes)?;
        w.finish()
    });
    match written {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(Error::other(e))
        }
    }
}

impl Desktop {
    /// Ask the user whether this program can have a picture.
    pub fn ask_for_shot(&mut self, asker: Asker, app: &str, choose: bool) -> Result<()> {
        if self.shots.open.is_some() {
            // One question at a time.
            return self.tell_asker(&asker, None);
        }
        let Some(whole) = soft(self.take_shot())? else { return self.tell_asker(&asker, None) };
        let (w, h) = (whole.width() as i32, whole.height() as i32);
        let room = self.clear[0];
        let most = (PREVIEW.0.min(room.w - 80).max(100), PREVIEW.1.min(room.h - 240).max(60));
        let scale = (w as f32 / most.0 as f32).max(h as f32 / most.1 as f32).max(1.0);
        let side = |v: i32| ((v as f32 / scale) as usize).max(1);
        let small = whole.covering(side(w), side(h));

        let window = self.s.open("Screenshot", 1, 1)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "question", true);
        let page = ui.column(12.0);
        ui.set_expand(page, true, true);
        ui.add(ui.root(), page);
        // Whatever they call themselves, the question has to stay readable.
        let app: String = app.chars().filter(|c| !c.is_control()).take(40).collect();
        let title = ui.text(&format!("Give {app} a picture of the screen?"));
        ui.set_class(title, "title", true);
        ui.add(page, title);
        let about = ui.text(match choose {
            true => "Drag over the part that it should get, or click a monitor.",
            false => "This is what it gets, once.",
        });
        ui.set_class(about, "dim", true);
        ui.add(page, about);
        let view = ui.row(0.0);
        ui.set_class(view, "preview", true);
        ui.set_align(view, Align::Center, Align::Fill);
        ui.set_draggable(view, choose);
        ui.add(page, view);
        let end = ui.row(6.0);
        ui.add(page, end);
        let all = ui.button("Everything");
        ui.set_visible(all, choose);
        ui.add(end, all);
        let gap = ui.row(0.0);
        ui.set_expand(gap, true, false);
        ui.add(end, gap);
        let deny = ui.button("Don't allow");
        ui.add(end, deny);
        let allow = ui.button("Allow");
        ui.set_class(allow, "suggested", true);
        ui.add(end, allow);
        self.shots.open = Some(Shot {
            window,
            asker,
            whole,
            small,
            scale,
            view,
            part: None,
            choose,
            start: (0.0, 0.0),
            dragged: false,
            all,
            deny,
            allow,
            since: Instant::now(),
        });
        self.show_part();
        // Nothing has the keyboard's focus: whatever the user is typing must not say yes.
        let ui = self.s.ui(window);
        ui.focus(None);
        let (_, (w, h)) = ui.wanted_size();
        self.s.resize(window, w as u32, h as u32)?;
        let (x, y) = (room.x + (room.w - w as i32) / 2, (room.y + (room.h - h as i32) / 2).max(room.y + GAP));
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })
    }

    fn take_shot(&mut self) -> Result<Image> {
        let (about, handles) = self.s.call("compositor", "screenshot", map([]))?;
        let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no picture"))?;
        let (w, h) = (number(&about, "width") as usize, number(&about, "height") as usize);
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        let mut pixels = vec![0; w * h];
        if memory.words() < pixels.len() {
            return Err(Error::other("the compositor sent a part of a picture"));
        }
        memory.copy_out(0, &mut pixels);
        pixels.iter_mut().for_each(|p| *p |= 0xff00_0000);
        Image::new(w, h, pixels).ok_or_else(|| Error::other("the compositor sent an empty picture"))
    }

    fn show_part(&mut self) {
        let Some(s) = &self.shots.open else { return };
        let ui = self.s.ui(s.window);
        ui.clear(s.view);
        let image = mark(&s.small, s.part, s.scale);
        let (w, h) = (image.width() as f32, image.height() as f32);
        let image = ui.image(image, w, h);
        ui.add(s.view, image);
        ui.set_enabled(s.all, s.part.is_some());
    }

    /// The button went down somewhere on the question.
    pub fn shot_pressed(&mut self) {
        let Some(s) = &mut self.shots.open else { return };
        (s.start, s.dragged) = (self.s.ui(s.window).pointer(), false);
    }

    pub fn shot_action(&mut self, action: Action) -> Result<()> {
        let Some(s) = &mut self.shots.open else { return Ok(()) };
        let r = self.s.ui(s.window).rect(s.view);
        let (w, h) = (s.whole.width() as i32, s.whole.height() as i32);
        let scale = s.scale;
        let at = |(x, y): (f32, f32)| {
            let one = |v: f32, most: i32| ((v * scale).round() as i32).clamp(0, most);
            (one(x - r.x, w), one(y - r.y, h))
        };
        match action {
            Action::Clicked(id) if id == s.deny => return self.end_shot(false),
            Action::Clicked(id) if id == s.allow => {
                return if s.since.elapsed() < TOO_FAST { Ok(()) } else { self.end_shot(true) };
            }
            Action::Clicked(id) if id == s.all => s.part = None,
            Action::Clicked(id) if id == s.view && s.choose && !s.dragged => {
                let (x, y) = at(s.start);
                let on = Area::from(self.monitors.all()[self.monitors.at(x, y)].place());
                // They may have changed since.
                s.part = (on.x >= 0 && on.y >= 0 && on.right() <= w && on.bottom() <= h).then_some(on);
            }
            Action::Drag(id, x, y) if id == s.view && s.choose => {
                let far = (x - s.start.0).abs().max((y - s.start.1).abs());
                if far < MIN_DRAG && !s.dragged {
                    return Ok(());
                }
                s.dragged = true;
                let ((ax, ay), (bx, by)) = (at(s.start), at((x, y)));
                let new = Area { x: ax.min(bx), y: ay.min(by), w: (ax - bx).abs(), h: (ay - by).abs() };
                if new.w == 0 || new.h == 0 {
                    return Ok(());
                }
                s.part = Some(new);
            }
            _ => return Ok(()),
        }
        self.show_part();
        Ok(())
    }

    pub fn shot_key(&mut self, key: Key) -> Result<()> {
        if key == Key::Escape {
            self.end_shot(false)
        } else {
            Ok(())
        }
    }

    /// The program doesn't want it any more.
    pub fn forget_shot(&mut self, gone: impl Fn(&Asker) -> bool) -> Result<()> {
        match self.shots.open.take_if(|s| gone(&s.asker)) {
            Some(s) => self.s.close(s.window),
            None => Ok(()),
        }
    }

    pub fn end_shot(&mut self, allowed: bool) -> Result<()> {
        let Some(s) = self.shots.open.take() else { return Ok(()) };
        self.s.close(s.window)?;
        let folder = match allowed {
            true => soft(bwos::private_folder())?,
            false => None,
        };
        let Some(folder) = folder else { return self.tell_asker(&s.asker, None) };
        self.shots.count += 1;
        let path = folder.join(format!("screenshot-{}-{}.png", std::process::id(), self.shots.count));
        let picture = cut(&s.whole, s.part);
        // Large ones take a moment, and nothing else should wait for that.
        self.shots.saving.push((s.asker, std::thread::spawn(move || save(picture, path))));
        Ok(())
    }

    /// Tell programs about files that are ready.
    pub fn finish_shots(&mut self) -> Result<()> {
        let (done, saving) =
            std::mem::take(&mut self.shots.saving).into_iter().partition::<Vec<_>, _>(|(_, t)| t.is_finished());
        self.shots.saving = saving;
        for (asker, thread) in done {
            let path = thread.join().unwrap_or_else(|_| Err(Error::other("saving a screenshot failed")));
            let path = soft(path.map_err(Error::other))?;
            self.tell_asker(&asker, path.as_ref())?;
            self.shots.saved.extend(path);
            if self.shots.saved.len() > KEEP {
                let _ = std::fs::remove_file(self.shots.saved.pop_front().expect("there are some"));
            }
        }
        Ok(())
    }

    /// Without a path, there is no picture.
    fn tell_asker(&mut self, (who, id): &Asker, path: Option<&PathBuf>) -> Result<()> {
        let path = path.and_then(|p| p.to_str()).unwrap_or_default();
        self.s.post(who, "screenshot-done", map([("id", (*id).into()), ("path", path.into())]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts() {
        let whole = Image::new(4, 3, (0..12).map(|i| 0xff00_0000 | (i * 0x01_0101)).collect()).unwrap();
        assert_eq!(cut(&whole, None).2.len(), 36);
        let part = Some(Area { x: 1, y: 1, w: 2, h: 2 });
        assert_eq!(cut(&whole, part), (2, 2, vec![5, 5, 5, 6, 6, 6, 9, 9, 9, 10, 10, 10]));
        let marked = mark(&whole, part, 1.0);
        assert_eq!((marked.pixels()[5], marked.pixels()[4]), (whole.pixels()[5], 0xffff_ffff));
    }
}
