// SPDX-License-Identifier: MIT
//! A one-window compositor with a memory buffer for a screen.
use crate::{engine::*, format::*, sys::*, *};
use std::io::Read;
use std::cell::RefCell;
use std::path::Path;
use std::process::{Child, Command};
use std::rc::{Rc, Weak};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

type Shared = Rc<RefCell<Engine>>;

/// Parsed fonts are large, so windows share them. Whole files are compared, not
/// hashes, so one app can't pass off its font as another's.
pub fn font(data: Vec<u8>) -> Result<Shared, &'static str> {
    thread_local!(static FONTS: RefCell<Vec<(Vec<u8>, Weak<RefCell<Engine>>)>> = const { RefCell::new(vec![]) });
    FONTS.with_borrow_mut(|fonts| {
        fonts.retain(|(_, e)| e.strong_count() > 0);
        if let Some(e) = fonts.iter().find(|(d, _)| *d == data).and_then(|(_, e)| e.upgrade()) { return Ok(e); }
        let e = Rc::new(RefCell::new(Engine::new(&data)?));
        fonts.push((data, Rc::downgrade(&e)));
        Ok(e)
    })
}

pub struct Scene { engine: Shared, nodes: Vec<Node>, layout: Layout, image: Map, pub bytes: usize }

enum Content { Nothing, Lazy(Scene), Buffers { maps: [Map; 2], current: usize } }

pub struct Window {
    conn: Conn,
    pub child: Child,
    content: Content,
    pub size: (usize, usize),
    pub screen: Vec<u32>,
    /// Why the last scene was turned down.
    pub refused: Option<String>,
}

impl Scene {
    /// Everything here comes from the app and is checked before use.
    pub fn accept(mut files: Vec<std::fs::File>, known: Option<Shared>, (w, h): (usize, usize)) -> Res<Scene> {
        let new_font = if files.len() == 3 { files.pop() } else { None };
        let [scene, image]: [_; 2] = files.try_into().map_err(|_| "wrong number of files")?;
        if !has_seals(&scene, FROZEN) || !has_seals(&image, FIXED) { return Err("file is not sealed".into()); }
        let limit = (4 + MAX_NODES * 8) * 4 + MAX_TEXT;
        let bytes = scene.metadata()?.len() as usize;
        if bytes > limit { return Err("scene too large".into()); }
        let image_len = (image.metadata()?.len() as usize).min(BUFFER_BYTES);
        let nodes = parse(Map::new(&scene, bytes, false)?.bytes(), image_len)?;
        let engine = match new_font {
            Some(f) => {
                let mut data = Vec::new();
                f.take(32 << 20).read_to_end(&mut data)?;
                font(data)?
            }
            None => known.ok_or("no font")?,
        };
        let layout = engine.borrow().layout(&nodes, w, h)?;
        Ok(Scene { engine, nodes, layout, image: Map::new(&image, image_len, false)?, bytes })
    }
}

impl Window {
    pub fn open(app: &Path, mode: &str, size: (usize, usize)) -> Res<Window> {
        let (conn, theirs) = pair()?;
        let child = Command::new(app).arg(mode).stdin(theirs.0).spawn()?;
        let mut w = Window { conn, child, content: Content::Nothing, size, screen: vec![0; size.0 * size.1], refused: None };
        w.conn.send(RESIZE, &[size.0 as u32, size.1 as u32], &[])?;
        w.receive()?;
        Ok(w)
    }

    fn font(&self) -> Option<Shared> { if let Content::Lazy(s) = &self.content { Some(s.engine.clone()) } else { None } }
    pub fn is_lazy(&self) -> bool { matches!(self.content, Content::Lazy(_)) }
    pub fn scene_bytes(&self) -> usize { if let Content::Lazy(s) = &self.content { s.bytes } else { 0 } }

    /// Wait until the app has provided something new, then draw it.
    pub fn receive(&mut self) -> Res<()> {
        let (w, h) = self.size;
        loop {
            let (msg, files) = self.conn.recv()?;
            match msg[0] {
                SCENE => match Scene::accept(files, self.font(), self.size) {
                    Ok(s) => { self.content = Content::Lazy(s); break; }
                    Err(e) => {
                        self.refused = Some(e.to_string());
                        self.conn.send(REFUSED, &[w as u32, h as u32], &[])?;
                    }
                },
                BUFFERS => {
                    let [a, b]: [_; 2] = files.try_into().map_err(|_| "expected two files")?;
                    if !has_seals(&a, FIXED) || !has_seals(&b, FIXED) { return Err("buffer is not sealed".into()); }
                    let maps = [Map::new(&a, BUFFER_BYTES, false)?, Map::new(&b, BUFFER_BYTES, false)?];
                    self.content = Content::Buffers { maps, current: 0 };
                }
                FRAME => {
                    let Content::Buffers { current, .. } = &mut self.content else { return Err("frame without buffers".into()) };
                    if msg[1] > 1 || (msg[2] as usize, msg[3] as usize) != (w, h) { return Err("bad frame".into()); }
                    *current = msg[1] as usize;
                    break;
                }
                _ => return Err("unknown message".into()),
            }
        }
        self.redraw();
        Ok(())
    }

    /// Put the window on screen again, with nothing changed.
    pub fn redraw(&mut self) {
        let (w, h) = self.size;
        match &mut self.content {
            Content::Lazy(s) => s.engine.borrow_mut().draw(&s.nodes, &s.layout, s.image.pixels(), &mut self.screen, w),
            Content::Buffers { maps, current } => self.screen.copy_from_slice(&maps[*current].pixels()[..w * h]),
            Content::Nothing => {}
        }
    }

    /// Returns once the screen shows a correct window at the new size.
    pub fn resize(&mut self, w: usize, h: usize) -> Res<()> {
        self.size = (w, h);
        self.screen.resize(w * h, 0);
        if let Content::Lazy(s) = &mut self.content {
            // No message to the app: the scene says how to lay itself out.
            s.layout = s.engine.borrow().layout(&s.nodes, w, h)?;
            self.redraw();
            return Ok(());
        }
        self.conn.send(RESIZE, &[w as u32, h as u32], &[])?;
        self.receive()
    }

    pub fn click(&mut self, x: u32, y: u32) -> Res<()> {
        self.conn.send(CLICK, &[x, y, self.size.0 as u32, self.size.1 as u32], &[])?;
        self.receive()
    }

    pub fn stall(&mut self, ms: u32) -> Res<()> { Ok(self.conn.send(STALL, &[ms], &[])?) }
}

impl Drop for Window {
    fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); }
}
