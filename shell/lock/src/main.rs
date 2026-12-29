// SPDX-License-Identifier: MIT
//! Asks for the user's password while the screen is locked.
//!
//!     bw-lock [--clock "DATE  TIME"]
//!
//! The compositor does the locking. It shows only the windows of this program then, and
//! nothing at all if this one isn't running. So whatever goes wrong here, the screen stays
//! locked. This program is always there, but has windows only while it is needed.
use bw_app::{map, Align, Id, Image, Key, Level, Monitors, News, Session, Settings, Shell, SystemEvent};
use bwos::auth::{can_check_passwords, check_password, Secret, Verdict};
use std::io::{Error, Result};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const CSS: &str = include_str!("lock.css");
/// How often to look whether the password was checked.
const LOOK: Duration = Duration::from_millis(50);
/// More would only make the field wider.
const DOTS: usize = 20;

/// One for each monitor.
struct Screen {
    window: u32,
    size: (u32, u32),
    time: Id,
    date: Id,
}

/// Where the password goes. There is one on every monitor, unified, so what is set on this one shows on all.
struct Field {
    window: u32,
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
    field: Option<Field>,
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
        let areas: Vec<_> = self.monitors.all().iter().map(|m| m.place()).collect();
        for (i, (x, y, w, h)) in areas.into_iter().enumerate() {
            let size = (w as u32, h as u32);
            let window = self.s.open("Lock screen", size.0, size.1)?;
            let ui = self.s.ui(window);
            let card = ui.column(2.0);
            ui.set_class(card, "card", true);
            ui.set_expand(card, true, true);
            ui.set_align(card, Align::Center, Align::Center);
            let (time, date) = (ui.text(""), ui.text(""));
            ui.set_class(time, "time", true);
            for text in [time, date] {
                ui.set_align(text, Align::Center, Align::Center);
                ui.add(card, text);
            }
            let (edge, dots, status) = (ui.row(0.0), ui.text(""), ui.text(""));
            ui.set_class(edge, "password", true);
            ui.set_class(dots, "dots", true);
            ui.set_class(status, "status", true);
            ui.set_align(status, Align::Center, Align::Center);
            ui.set_label(edge, "Password");
            ui.set_focusable(edge, true);
            ui.add(edge, dots);
            ui.add(card, edge);
            ui.add(card, status);
            ui.add(ui.root(), card);
            for (id, name) in [(edge, "lock.password"), (dots, "lock.dots"), (status, "lock.status")] {
                ui.unify(id, name);
            }
            if i == 0 {
                ui.focus(Some(edge));
                self.field = Some(Field { window, edge, dots, status });
            }
            self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: i == 0, hides: 0, held: false })?;
            self.screens.push(Screen { window, size, time, date });
        }
        let path = self.s.settings().wallpaper.clone();
        if !path.is_empty() {
            let mut sizes: Vec<_> = self.screens.iter().map(|s| s.size).collect();
            sizes.sort();
            sizes.dedup();
            sizes.into_iter().try_for_each(|(w, h)| self.s.read_picture(&path, w, h))?;
        }
        self.show_time();
        self.show_field();
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        self.field = None;
        std::mem::take(&mut self.screens).iter().try_for_each(|s| self.s.close(s.window))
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
        for s in &self.screens {
            let ui = self.s.ui(s.window);
            for (id, text) in [(s.date, date), (s.time, time)] {
                if ui.text_of(id) != text {
                    ui.set_text(id, text);
                }
            }
        }
    }

    fn show_field(&mut self) {
        let Some(f) = &self.field else { return };
        let n = self.password.len();
        let ui = self.s.ui(f.window);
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
            let until = match self.checking {
                Some(_) => Some(LOOK),
                None => self.locked.then(minute),
            };
            match self.s.next(until.map(|t| Instant::now() + t))? {
                News::Typed(_, text) => self.typed(&text),
                News::Key(_, key) => self.key(key),
                News::System(SystemEvent::Locked { locked }) if locked != self.locked => self.set_locked(locked)?,
                News::System(e) if self.monitors.hear(&e) && self.locked => self.open()?,
                News::Picture { size, image, .. } => self.use_wallpaper(size, image),
                News::Call(c) => self.s.reply(&c, Err(format!("lock has no method {}", c.member)))?,
                _ => {}
            }
            self.look()?;
            self.show_time();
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
        field: None,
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
