// SPDX-License-Identifier: MIT
//! Asks for the user's password while the screen is locked.
//!
//!     bw-lock [--clock "DATE  TIME"]
//!
//! The compositor does the locking. It shows only the windows of this program then, and
//! nothing at all if this one isn't running. So whatever goes wrong here, the screen stays
//! locked. This program is always there, but has windows only while it is needed.
//!
//! What is on the screen, and where, is in the settings. Nothing can be moved here.
mod sound;

use bw_app::sound::{Change, Device, Slider};
use bw_app::widgets::{Kind, Placed};
use bw_app::{map, Action, Align, Id, Image, Key, Level, Monitors, News, Session, Settings, Shell, SystemEvent};
use bwos::auth::{can_check_passwords, check_password, Secret, Verdict};
use sound::Sound;
use std::io::{Error, Result};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const CSS: &str = include_str!("lock.css");
/// How often to look whether the password was checked.
const LOOK: Duration = Duration::from_millis(50);
/// More would only make the field wider.
const DOTS: usize = 20;
/// The least between widgets and the edges of the screen
const EDGE: i32 = 24;

fn front(x: i32, y: i32, keyboard: bool) -> Shell {
    Shell { level: Level::Overlay, x, y, keyboard, hides: 0, held: false }
}

/// The background of one monitor.
struct Screen {
    window: u32,
    size: (u32, u32),
}

/// A widget on one monitor, in a small window in front of the background.
struct Piece {
    window: u32,
    placed: Placed,
    /// The room on its monitor
    room: (i32, i32, i32, i32),
    /// Where it is now
    area: (i32, i32, u32, u32),
    inside: Inside,
}

enum Inside {
    /// The time and the date, or both in one
    Clock {
        time: Id,
        date: Option<Id>,
        both: bool,
    },
    Audio(Vec<Slider>),
    Password(Field),
}

/// Where the password goes. There may be one on every monitor, unified, so what is set on one shows on all.
#[derive(Clone, Copy)]
struct Field {
    edge: Id,
    dots: Id,
    status: Id,
}

struct Lock {
    s: Session,
    monitors: Monitors,
    fixed_clock: Option<String>,
    locked: bool,
    screens: Vec<Screen>,
    /// Those for the password are the last, so they are in front.
    pieces: Vec<Piece>,
    /// While there are widgets for that
    sound: Option<Sound>,
    password: Secret,
    /// Checking takes a while, so a thread does that.
    checking: Option<Receiver<Result<Verdict>>>,
    /// Enter was pressed meanwhile, so the next one is complete too.
    is_next_complete: bool,
    /// Some users have no password. One try for them, but Enter is also how people wake
    /// up a screen, and too many wrong ones may count against them.
    tried_nothing: bool,
    status: String,
}

impl Lock {
    fn open(&mut self) -> Result<()> {
        self.close()?;
        let areas: Vec<_> = self.monitors.all().iter().map(|m| (m.id, m.place())).collect();
        for (_, (x, y, w, h)) in &areas {
            let size = (*w as u32, *h as u32);
            let window = self.s.open("Lock background", size.0, size.1)?;
            self.s.place(window, front(*x, *y, false))?;
            self.screens.push(Screen { window, size });
        }
        let ids: Vec<u32> = areas.iter().map(|(id, _)| *id).collect();
        let is_password = |p: &Placed| p.widget.kind == Kind::Password;
        let mut all = self.s.settings().lock.clone();
        all.sort_by_key(is_password);
        for placed in all {
            let mut on = placed.monitor.of(&ids);
            // Without its monitor it goes to the main one, because nobody could get in otherwise.
            if on.is_empty() && is_password(&placed) {
                on.push(0);
            }
            for (_, (x, y, w, h)) in on.into_iter().filter_map(|i| areas.get(i)) {
                let room = (x + EDGE, y + EDGE, (w - 2 * EDGE).max(1), (h - 2 * EDGE).max(1));
                self.open_piece(&placed, room)?;
            }
        }
        let has_sound = self.pieces.iter().any(|p| matches!(p.inside, Inside::Audio(_)));
        self.sound = has_sound.then(Sound::start);
        let path = self.s.settings().wallpaper.clone();
        if !path.is_empty() {
            let mut sizes: Vec<_> = self.screens.iter().map(|s| s.size).collect();
            sizes.sort();
            sizes.dedup();
            sizes.into_iter().try_for_each(|(w, h)| self.s.read_picture(&path, w, h))?;
        }
        self.show_time();
        self.show_field();
        self.arrange()
    }

    fn open_piece(&mut self, placed: &Placed, room: (i32, i32, i32, i32)) -> Result<()> {
        let is_password = placed.widget.kind == Kind::Password;
        // Only one of those can have the keyboard.
        let first = is_password && self.field().is_none();
        let window = self.s.open(if is_password { "Lock screen" } else { "Lock widget" }, 1, 1)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "piece", true);
        let card = ui.column(2.0);
        ui.set_class(card, "card", true);
        ui.set_expand(card, true, true);
        ui.add(ui.root(), card);
        let look = placed.widget.variant_name();
        let inside = match placed.widget.kind {
            Kind::Password => {
                ui.set_class(card, "field", true);
                let (edge, dots, status) = (ui.row(0.0), ui.text(""), ui.paragraph(""));
                ui.set_class(edge, "password", true);
                ui.set_class(dots, "dots", true);
                ui.set_class(status, "status", true);
                ui.set_align(status, Align::Center, Align::Center);
                ui.set_label(edge, "Password");
                ui.set_focusable(edge, true);
                ui.add(edge, dots);
                ui.add(card, edge);
                ui.add(card, status);
                for (id, name) in [(edge, "lock.password"), (dots, "lock.dots"), (status, "lock.status")] {
                    ui.unify(id, name);
                }
                if first {
                    ui.focus(Some(edge));
                }
                Inside::Password(Field { edge, dots, status })
            }
            Kind::Audio => {
                let devices: &[Device] = match look {
                    Some("microphone") => &[Device::Microphone],
                    Some("both") => &[Device::Speaker, Device::Microphone],
                    _ => &[Device::Speaker],
                };
                let one = |d: &Device| {
                    let (row, slider) = Slider::new(ui, *d, true);
                    ui.add(card, row);
                    slider
                };
                Inside::Audio(devices.iter().map(one).collect())
            }
            // A clock. There is nothing else that may be here.
            _ => {
                let time = ui.text("");
                let is_large = !matches!(look, Some("time" | "date"));
                ui.set_class(time, if is_large { "time" } else { "small" }, true);
                let date = is_large.then(|| ui.text(""));
                for text in [Some(time), date].into_iter().flatten() {
                    ui.set_align(text, Align::Center, Align::Center);
                    ui.add(card, text);
                }
                Inside::Clock { time, date, both: look == Some("date") }
            }
        };
        self.s.place(window, front(room.0, room.1, first))?;
        self.pieces.push(Piece { window, placed: placed.clone(), room, area: (room.0, room.1, 1, 1), inside });
        Ok(())
    }

    /// Give each widget its size and place, which change with what it says.
    fn arrange(&mut self) -> Result<()> {
        let mut of_field = None;
        for p in &mut self.pieces {
            let mut size = self.s.ui(p.window).wanted_size().1;
            let is_first = of_field.is_none();
            if matches!(p.inside, Inside::Password(_)) {
                // The others are the same, but may not know yet.
                size = *of_field.get_or_insert(size);
            }
            let (x, y, w, h) = p.room;
            let size = ((size.0 as i32).clamp(1, w), (size.1 as i32).clamp(1, h));
            let corner = p.placed.corner((w, h), size);
            let area = (x + corner.0, y + corner.1, size.0 as u32, size.1 as u32);
            if area != p.area {
                p.area = area;
                self.s.resize(p.window, area.2, area.3)?;
                let keyboard = is_first && of_field.is_some();
                self.s.place(p.window, front(area.0, area.1, keyboard))?;
            }
        }
        Ok(())
    }

    /// The window for the password that has the keyboard
    fn field(&self) -> Option<(u32, Field)> {
        self.pieces.iter().find_map(|p| match p.inside {
            Inside::Password(f) => Some((p.window, f)),
            _ => None,
        })
    }

    fn close(&mut self) -> Result<()> {
        self.sound = None;
        let pieces = std::mem::take(&mut self.pieces).into_iter().map(|p| p.window);
        let screens = std::mem::take(&mut self.screens).into_iter().map(|s| s.window);
        pieces.chain(screens).try_for_each(|w| self.s.close(w))
    }

    fn set_locked(&mut self, locked: bool) -> Result<()> {
        // What was typed before is about another time.
        self.password.clear();
        self.checking = None;
        self.is_next_complete = false;
        self.tried_nothing = false;
        self.status.clear();
        self.locked = locked;
        if !locked {
            return self.close();
        }
        self.s.apply(Settings::load())?;
        self.open()
    }

    fn show_time(&mut self) {
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        let now = self.fixed_clock.clone().unwrap_or_else(|| {
            let t = bwos::local_time();
            format!("{}, {} {}  {:02}:{:02}", DAYS[t.weekday], t.day, MONTHS[t.month], t.hour, t.minute)
        });
        let (date, time) = now.rsplit_once("  ").unwrap_or(("", &now));
        for p in &self.pieces {
            let Inside::Clock { time: id, date: below, both } = p.inside else { continue };
            let ui = self.s.ui(p.window);
            for (id, text) in [(Some(id), if both { &now } else { time }), (below, date)] {
                if let Some(id) = id.filter(|id| ui.text_of(*id) != text) {
                    ui.set_text(id, text);
                }
            }
        }
    }

    fn show_field(&mut self) {
        let Some((window, f)) = self.field() else { return };
        let n = self.password.len();
        let ui = self.s.ui(window);
        ui.set_class(f.edge, "empty", n == 0);
        ui.set_text(f.dots, &if n == 0 { "Password".into() } else { "•".repeat(n.min(DOTS)) });
        ui.set_text(f.status, if self.checking.is_some() { "Checking…" } else { &self.status });
    }

    fn typed(&mut self, text: &str) {
        self.password.push(text);
        self.status.clear();
        self.show_field();
    }

    fn key(&mut self, key: Key) {
        match key {
            Key::Backspace => self.password.pop(),
            Key::Escape => {
                self.password.clear();
                self.is_next_complete = false;
            }
            Key::Enter if self.checking.is_some() => {
                self.is_next_complete = !self.password.is_empty();
                return;
            }
            Key::Enter => {
                if self.password.is_empty() && std::mem::replace(&mut self.tried_nothing, true) {
                    return;
                }
                let password = std::mem::take(&mut self.password);
                let (tell, answer) = channel();
                std::thread::spawn(move || tell.send(check_password(&password)));
                self.checking = Some(answer);
            }
            _ => return,
        }
        self.show_field();
    }

    /// Unlock if the password was right.
    fn look(&mut self) -> Result<()> {
        let Some(answer) = &self.checking else { return Ok(()) };
        let answer = match answer.try_recv() {
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => Err(Error::other("it broke off")),
            Ok(answer) => answer,
        };
        self.checking = None;
        match answer {
            // The compositor says when it is done.
            Ok(Verdict { right: true, .. }) => drop(self.s.call("compositor", "unlock", map([]))?),
            Ok(Verdict { says, .. }) if says.is_empty() => self.status = "Wrong password".into(),
            Ok(Verdict { says, .. }) => self.status = says.join(" "),
            Err(e) => {
                eprintln!("lock: can't check the password: {e}");
                self.status = format!("Can't check the password: {e}");
            }
        }
        self.show_field();
        if std::mem::take(&mut self.is_next_complete) {
            self.key(Key::Enter);
        }
        Ok(())
    }

    /// The user moved a slider, or clicked on its symbol.
    fn sound_action(&mut self, window: u32, action: &Action) {
        let Some(piece) = self.pieces.iter().find(|p| p.window == window) else { return };
        let (Inside::Audio(sliders), Some(sound)) = (&piece.inside, &mut self.sound) else { return };
        let ui = self.s.ui(window);
        if let Some((device, change)) = sliders.iter().find_map(|s| Some((s.device, s.change(ui, action)?))) {
            sound.moving = matches!(change, Change::Percent(_)).then_some((window, device));
            sound.ask(Some((device, change)));
        }
    }

    /// Show how loud it is, if that is known by now.
    fn show_sound(&mut self) {
        let Some(sound) = &mut self.sound else { return };
        let Some(volumes) = sound.hear() else { return };
        for p in &mut self.pieces {
            let Inside::Audio(sliders) = &mut p.inside else { continue };
            for s in sliders {
                // One that is being moved is right already.
                let moving = sound.moving == Some((p.window, s.device));
                s.show(self.s.ui(p.window), volumes[s.device as usize], moving);
            }
        }
        sound.moving = None;
    }

    fn use_wallpaper(&mut self, size: (u32, u32), image: Option<Image>) {
        // Without one it looks like the theme.
        let Some(image) = image else { return };
        for s in self.screens.iter().filter(|s| s.size == size) {
            let ui = self.s.ui(s.window);
            ui.set_class(ui.root(), "wallpaper", true);
            ui.set_backdrop(ui.root(), Some(image.clone()));
        }
    }

    fn run(&mut self) -> Result<()> {
        self.s.ready()?;
        loop {
            let minute = || Duration::from_secs(60 - bwos::local_time().second.min(59) as u64);
            let mut until = match self.checking {
                Some(_) => Some(LOOK),
                None => self.locked.then(minute),
            };
            if let Some(sound) = &mut self.sound {
                until = until.min(Some(sound.due()));
            }
            match self.s.next(until.map(|t| Instant::now() + t))? {
                News::Typed(_, text) => self.typed(&text),
                News::Key(_, key) => self.key(key),
                News::System(SystemEvent::Locked { locked }) if locked != self.locked => self.set_locked(locked)?,
                News::System(e) if self.monitors.hear(&e) && self.locked => self.open()?,
                News::Picture { size, image, .. } => self.use_wallpaper(size, image),
                News::Action(window, action) => self.sound_action(window, &action),
                News::Call(c) => self.s.reply(&c, Err(format!("lock has no method {}", c.member)))?,
                _ => {}
            }
            self.look()?;
            self.show_time();
            self.show_sound();
            self.arrange()?;
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let fixed_clock = match (args.next().as_deref(), args.next()) {
        (None, _) => None,
        (Some("--clock"), Some(text)) => Some(text),
        _ => return Err(Error::other("usage: bw-lock [--clock TEXT]")),
    };
    // The compositor locks only if this program is there. Better not at all than for good.
    if let Err(e) = can_check_passwords() {
        eprintln!("lock: the screen can't be locked, because nothing could check the password: {e}");
        return Ok(());
    }
    let mut lock = Lock {
        s: Session::new(CSS)?,
        monitors: Monitors::default(),
        fixed_clock,
        locked: false,
        screens: vec![],
        pieces: vec![],
        sound: None,
        password: Secret::new(),
        checking: None,
        is_next_complete: false,
        tried_nothing: false,
        status: String::new(),
    };
    lock.run()
}

fn main() -> Result<()> {
    bwbus::until_session_ends(run())
}
