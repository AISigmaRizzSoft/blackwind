// SPDX-License-Identifier: MIT
//! Pictures of the screen for other programs. Unless the user has decided about the
//! app before, they are asked and see what it would get. The picture is from before the question, so
//! the question isn't on it, and what shows can't change until the answer.
//!
//! If the user can choose the part, the screenshot tool does all that. Without one, there is a simple question here too.
use crate::panels::Area;
use crate::questions::{readable, Buttons, Said, Subject};
use crate::{flag, number, soft, Desktop};
use bw_app::{map, Action, Align, Id, Image, Key, Value};
use bwos::{Access, SharedMemory};
use std::collections::VecDeque;
use std::io::{BufWriter, Error, Result};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The program with the screenshot tool
pub const TOOL: &str = "screenshot";
/// The preview is at most this large.
const PREVIEW: (i32, i32) = (720, 400);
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
    /// The app and what is known about it. Not if an older program asked.
    subject: Option<Subject>,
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
    buttons: Buttons,
    since: Instant,
}

/// The screenshot tool has the question.
struct AtTool {
    asker: Asker,
    subject: Option<Subject>,
    id: i64,
    /// Where the picture will be
    path: PathBuf,
}

#[derive(Default)]
pub struct Shots {
    open: Option<Shot>,
    at_tool: Option<AtTool>,
    saving: Vec<(Asker, JoinHandle<Result<PathBuf>>)>,
    saved: VecDeque<PathBuf>,
    count: u32,
}

impl Shots {
    /// When to look again, if there is something to wait for.
    pub fn due(&self) -> Option<Instant> {
        (!self.saving.is_empty()).then(|| Instant::now() + LOOK)
    }

    /// The user is being asked.
    pub fn is_open(&self) -> bool {
        self.open.is_some() || self.at_tool.is_some()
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
    /// Ask the user whether this app can have a picture, unless they have said so before. `process` is one of its own.
    pub fn ask_for_shot(&mut self, asker: Asker, app: String, process: Option<i64>, choose: bool) -> Result<()> {
        let subject = match process {
            Some(process) => match self.may(process, "screenshot")? {
                Some(s) if s.answer != "deny" => Some(s),
                _ => return self.tell_asker(&asker, None),
            },
            None => None,
        };
        let allowed = subject.as_ref().is_some_and(|s| s.answer == "allow");
        if allowed && !choose {
            return match soft(self.take_shot())? {
                Some(whole) => self.save_shot(asker, &whole, None),
                None => self.tell_asker(&asker, None),
            };
        }
        if self.shots.is_open() || self.questions.window().is_some() {
            // One question at a time.
            return self.tell_asker(&asker, None);
        }
        let app = readable(subject.as_ref().map_or(&app, |s| &s.name));
        if choose {
            match self.ask_with_tool(&asker, &app, &subject)? {
                Some(true) => return Ok(()),
                // The user is busy with it.
                Some(false) => return self.tell_asker(&asker, None),
                None => {}
            }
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
        let title = ui.text(&match allowed {
            true => format!("Which part of the screen should {app} get?"),
            false => format!("Give {app} a picture of the screen?"),
        });
        ui.set_class(title, "title", true);
        ui.add(page, title);
        let about = ui.text(match choose {
            true => "Drag over the part that it should get, or click a monitor.",
            false => "This is what it gets.",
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
        let buttons = Buttons::new(ui, end, !allowed && subject.as_ref().is_some_and(Subject::can_be_kept));
        self.shots.open = Some(Shot {
            window,
            asker,
            subject,
            whole,
            small,
            scale,
            view,
            part: None,
            choose,
            start: (0.0, 0.0),
            dragged: false,
            all,
            buttons,
            since: Instant::now(),
        });
        self.show_part();
        self.place_question(window)
    }

    /// Have the screenshot tool ask. None if there is no such tool.
    fn ask_with_tool(&mut self, asker: &Asker, app: &str, subject: &Option<Subject>) -> Result<Option<bool>> {
        // Whoever asked has to hear of it if the tool crashes. This fails if it isn't running.
        let watch = map([("program", TOOL.into())]);
        if soft(self.s.call("systemb", "tell-when-gone", watch))?.is_none() {
            return Ok(None);
        }
        let Some(path) = self.new_path()? else { return Ok(Some(false)) };
        let id = i64::from(self.shots.count);
        let place = path.to_str().unwrap_or_default();
        let rules = subject.as_ref().is_some_and(Subject::can_be_kept);
        let body = map([("id", id.into()), ("app", app.into()), ("path", place.into()), ("rules", rules.into())]);
        let Some((answer, _)) = soft(self.s.call(TOOL, "choose-shot", body))? else { return Ok(None) };
        let taken = flag(&answer, "taken");
        if taken {
            self.shots.at_tool = Some(AtTool { asker: asker.clone(), subject: subject.clone(), id, path });
        }
        Ok(Some(taken))
    }

    /// The user is done with the tool.
    pub fn shot_chosen(&mut self, body: &Value) -> Result<()> {
        let id = body.get("id").and_then(Value::int);
        let Some(t) = self.shots.at_tool.take_if(|t| Some(t.id) == id) else { return Ok(()) };
        if let Some(subject) = t.subject.filter(|_| flag(body, "never")) {
            self.keep_answer(&subject, Said::Never)?;
        }
        let path = flag(body, "given").then_some(t.path);
        self.hand_over(&t.asker, path)?;
        self.next_question()
    }

    /// The tool crashed.
    pub fn tool_left(&mut self) -> Result<()> {
        let Some(t) = self.shots.at_tool.take() else { return Ok(()) };
        self.tell_asker(&t.asker, None)?;
        self.next_question()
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
            Action::Clicked(id) if s.buttons.said(id, s.since).is_some() => {
                let said = s.buttons.said(id, s.since).unwrap_or(Said::No);
                return self.end_shot(said);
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
            self.end_shot(Said::No)
        } else {
            Ok(())
        }
    }

    /// The program doesn't want it any more.
    pub fn forget_shot(&mut self, gone: impl Fn(&Asker) -> bool) -> Result<()> {
        if let Some(s) = self.shots.open.take_if(|s| gone(&s.asker)) {
            self.s.close(s.window)?;
        } else if let Some(t) = self.shots.at_tool.take_if(|t| gone(&t.asker)) {
            self.s.post(TOOL, "forget-shot", map([("id", t.id.into())]))?;
        } else {
            return Ok(());
        }
        self.next_question()
    }

    pub fn end_shot(&mut self, said: Said) -> Result<()> {
        let Some(s) = self.shots.open.take() else { return Ok(()) };
        self.s.close(s.window)?;
        if let Some(subject) = &s.subject {
            self.keep_answer(subject, said)?;
        }
        match said.allows() {
            true => self.save_shot(s.asker, &s.whole, s.part)?,
            false => self.tell_asker(&s.asker, None)?,
        }
        self.next_question()
    }

    /// For the next picture.
    fn new_path(&mut self) -> Result<Option<PathBuf>> {
        let Some(folder) = soft(bwos::private_folder())? else { return Ok(None) };
        self.shots.count += 1;
        Ok(Some(folder.join(format!("screenshot-{}-{}.png", std::process::id(), self.shots.count))))
    }

    fn save_shot(&mut self, asker: Asker, whole: &Image, part: Option<Area>) -> Result<()> {
        let Some(path) = self.new_path()? else { return self.tell_asker(&asker, None) };
        let picture = cut(whole, part);
        // Large ones take a moment, and nothing else should wait for that.
        self.shots.saving.push((asker, std::thread::spawn(move || save(picture, path))));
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
            self.hand_over(&asker, path)?;
        }
        Ok(())
    }

    fn hand_over(&mut self, asker: &Asker, path: Option<PathBuf>) -> Result<()> {
        self.tell_asker(asker, path.as_ref())?;
        self.shots.saved.extend(path);
        if self.shots.saved.len() > KEEP {
            let _ = std::fs::remove_file(self.shots.saved.pop_front().expect("there are some"));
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
