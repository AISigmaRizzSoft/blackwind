// SPDX-License-Identifier: MIT
//! Small icons on a panel, of programs that run without a window or want
//! attention. The programs say what is there and get told about clicks. They may
//! be slow or stuck, so nothing here ever waits for them.
use crate::icons::read_png;
use crate::panels::Spot;
use crate::widgets::{views, Inside};
use crate::{flag, number, soft, text, Desktop, Do, Entry};
use bw_app::{map, Align, Call, Image, Press, Value};
use bwos::{Access, Handle, SharedMemory};
use std::io::Result;
use std::rc::Rc;
use std::time::{Duration, Instant};

const MAX_ICONS: usize = 32;
/// Width and height of pixels that are sent.
const MAX_SIDE: u32 = 512;
const SIZE: f32 = 20.0;
/// How many menus can lead to each other.
const MAX_DEPTH: usize = 8;
/// A menu that comes later than this would be a surprise.
const PATIENCE: Duration = Duration::from_secs(5);

/// Who it belongs to, and what they call it.
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub owner: String,
    pub id: i64,
}

struct Item {
    icon: Icon,
    title: String,
    image: Option<Image>,
    attention: bool,
}

#[derive(Default)]
pub struct Tray {
    items: Vec<Item>,
    /// Which icon was clicked last, unless something else happened since.
    pub asked: Option<(Icon, Spot, Instant)>,
}

/// Whether this can be an icon.
pub fn check(body: &Value) -> std::result::Result<(), String> {
    body.get("id").and_then(Value::int).ok_or("id must be a number")?;
    match text(body, "title").is_empty() {
        true => Err("title must be text".into()),
        false => Ok(()),
    }
}

fn pixels(body: &Value, handle: Handle) -> Option<Image> {
    let (w, h) = (number(body, "width"), number(body, "height"));
    let memory = SharedMemory::open(handle, Access::ReadOnly).ok()?;
    if w > MAX_SIDE || h > MAX_SIDE || memory.words() < (w * h) as usize {
        return None;
    }
    let mut pixels = vec![0; (w * h) as usize];
    memory.copy_out(0, &mut pixels);
    Image::new(w as usize, h as usize, pixels)
}

/// What a program wants in its menu.
fn entries(list: &Value, icon: &Icon, depth: usize) -> Rc<Vec<Entry>> {
    let list = list.get("entries").and_then(Value::list).unwrap_or_default();
    let mut all: Vec<Entry> = list
        .iter()
        .map(|e| {
            let choose = Do::Choose(icon.clone(), e.get("id").and_then(Value::int).unwrap_or(0));
            let mark = e.get("on").and_then(Value::bool).map(|on| match (on, flag(e, "round")) {
                (false, _) => "",
                (true, false) => "✓",
                (true, true) => "•",
            });
            let enabled = e.get("enabled").and_then(Value::bool).unwrap_or(true);
            let name: String = text(e, "name").chars().filter(|c| !c.is_control()).take(100).collect();
            Entry { name, what: choose, enabled, mark, more: false }
        })
        .collect();
    for (e, entry) in list.iter().zip(&mut all).filter(|(e, _)| e.get("entries").is_some() && depth < MAX_DEPTH) {
        // How the user got there is added when this is shown.
        entry.more = true;
        entry.what = Do::Open(vec![entries(e, icon, depth + 1)]);
    }
    Rc::new(all)
}

impl Desktop {
    pub fn tray_set(&mut self, mut call: Call) -> Result<()> {
        let body = &call.body;
        let icon = Icon { owner: call.from.clone(), id: body.get("id").and_then(Value::int).unwrap_or(0) };
        let image = match call.handles.pop() {
            Some(handle) => pixels(body, handle),
            // Not kept by path, since programs may write another to the same file.
            None => Some(text(body, "icon")).filter(|p| !p.is_empty()).and_then(|p| read_png(&p)),
        };
        let title = text(body, "title").chars().take(100).collect();
        let new = Item { icon, title, image, attention: flag(body, "attention") };
        let known = self.tray.items.iter().any(|i| i.icon.owner == new.icon.owner);
        let full = self.tray.items.len() >= MAX_ICONS;
        match self.tray.items.iter_mut().find(|i| i.icon == new.icon) {
            Some(old) => *old = new,
            None if full => {
                eprintln!("shell: too many icons in the tray, so {} gets none", new.title);
                return Ok(());
            }
            None => self.tray.items.push(new),
        }
        if !known {
            let left = map([("program", call.from.as_str().into())]);
            if soft(self.s.call("systemb", "tell-when-gone", left))?.is_none() {
                // It is gone already.
                self.tray.items.retain(|i| i.icon.owner != call.from);
            }
        }
        self.show_tray()
    }

    pub fn tray_remove(&mut self, gone: impl Fn(&Icon) -> bool) -> Result<()> {
        let before = self.tray.items.len();
        self.tray.items.retain(|i| !gone(&i.icon));
        if self.tray.items.len() == before {
            return Ok(());
        }
        self.show_tray()
    }

    /// Bring the icons on the panels up to date. Buttons stay as long as their
    /// icon, so that it can change while the user is pressing it.
    pub fn show_tray(&mut self) -> Result<()> {
        let editing = self.editor.is_some();
        let items = &self.tray.items;
        for (window, _, _, views) in views!(self) {
            let ui = self.s.ui(window);
            for v in views {
                let Inside::Tray(buttons) = &mut v.inside else { continue };
                buttons.retain(|(button, icon)| {
                    let keep = items.iter().any(|i| i.icon == *icon);
                    if !keep {
                        ui.remove(*button);
                    }
                    keep
                });
                for i in items {
                    let button = match buttons.iter().find(|(_, icon)| *icon == i.icon) {
                        Some((button, _)) => *button,
                        None => {
                            let button = ui.empty_button(Press::Click);
                            ui.add(v.id, button);
                            buttons.push((button, i.icon.clone()));
                            button
                        }
                    };
                    ui.clear(button);
                    let picture = match &i.image {
                        Some(image) => {
                            let (w, h) = (image.width() as f32, image.height() as f32);
                            let scale = SIZE / w.max(h);
                            let picture = ui.image(image.clone(), w * scale, h * scale);
                            ui.set_align(picture, Align::Center, Align::Center);
                            picture
                        }
                        None => self.icons.widget(ui, &i.title, "", SIZE as u32),
                    };
                    ui.set_expand(picture, true, false);
                    ui.add(button, picture);
                    ui.set_label(button, &i.title);
                    ui.set_class(button, "attention", i.attention);
                }
                // An empty one would only leave a gap.
                ui.set_visible(v.id, editing || !items.is_empty());
            }
        }
        self.arrange()
    }

    pub fn tray_clicked(&mut self, icon: Icon, menu: bool, spot: Spot) -> Result<()> {
        let (Spot::Beside(_, crate::Area { x, y, .. }) | Spot::Above(x, y)) = spot;
        let body =
            map([("id", icon.id.into()), ("menu", menu.into()), ("x", (x as i64).into()), ("y", (y as i64).into())]);
        self.s.post(&icon.owner, "tray-click", body)?;
        self.tray.asked = Some((icon, spot, Instant::now()));
        Ok(())
    }

    /// Open the menu that a program sent, if the user is waiting for it.
    pub fn tray_menu(&mut self, of: Option<(String, i64)>, body: &Value) -> Result<()> {
        let waited = |a: &(Icon, Spot, Instant)| {
            of == Some((a.0.owner.clone(), a.0.id)) && a.2.elapsed() < PATIENCE && self.editor.is_none()
        };
        let Some((icon, spot, _)) = self.tray.asked.take_if(|a| waited(a)) else { return Ok(()) };
        let all = entries(body, &icon, 1);
        if all.iter().all(|e| e.name.is_empty()) {
            return Ok(());
        }
        self.open_path(spot, vec![all])
    }

    /// Open a menu that others may lead to.
    pub fn open_path(&mut self, spot: Spot, path: Vec<Rc<Vec<Entry>>>) -> Result<()> {
        let Some(last) = path.last() else { return Ok(()) };
        let mut list = vec![];
        if path.len() > 1 {
            list.push(Entry::new("‹ Back", Do::Open(path[..path.len() - 1].to_vec())));
            list.push(Entry::new("", Do::Nothing));
        }
        list.extend(last.iter().cloned().map(|mut e| {
            if let Do::Open(more) = &e.what {
                e.what = Do::Open([&path[..], more].concat());
            }
            e
        }));
        self.show_menu(spot, &list)
    }
}
