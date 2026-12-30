// SPDX-License-Identifier: MIT
//! Asking the user whether an app may do something, for programs that hold it back until then. Questions about
//! pictures of the screen show the picture, see `shots.rs`.
use crate::{soft, text, Desktop, GAP};
use bw_app::{map, Action, Align, Id, Key, Level, Shell, Ui, Value};
use std::collections::VecDeque;
use std::io::Result;
use std::time::{Duration, Instant};

/// The user has to have seen the question to say yes.
pub const TOO_FAST: Duration = Duration::from_millis(400);
/// Whoever wants to know more has to wait until these are answered.
const MOST: usize = 30;

/// What an app wants, with what that means.
const ABOUT: [(&str, &str, &str); 8] = [
    ("clipboard", "read what you copy", "Also while you use other apps, and passwords too."),
    ("microphone", "listen to the microphone", "Also while you use other apps."),
    (
        "shortcuts",
        "have shortcuts everywhere",
        "They work while you use other apps. Settings shows which ones they are.",
    ),
    (
        "typing",
        "type in other apps",
        "It also sees what you type there. Input methods and on-screen keyboards need this.",
    ),
    ("keys", "have all keyboard shortcuts", "While you use it, Super and the others are for this app."),
    ("awake", "keep the screen on", "While you can see it, the screen doesn't lock by itself."),
    ("notifications", "show notifications", "They appear in a corner, whatever you are doing."),
    ("sound", "play sound", "Without it, the app runs on in silence."),
];

/// What systemb says about an app and a permission.
#[derive(Clone)]
pub struct Subject {
    pub answer: String,
    /// What the user should know the app by
    pub name: String,
    /// What a rule for it would be about. Empty if there can't be one.
    kind: String,
    of: String,
    what: String,
}

/// The buttons at the end of a question.
#[derive(Clone, Copy)]
pub struct Buttons {
    never: Option<Id>,
    always: Option<Id>,
    no: Id,
    yes: Id,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Never,
    No,
    Yes,
    Always,
}

impl Said {
    pub fn allows(self) -> bool {
        matches!(self, Said::Yes | Said::Always)
    }
}

impl Buttons {
    /// `with_rules` is for whether the user can decide it for good.
    pub fn new(ui: &mut Ui, row: Id, with_rules: bool) -> Buttons {
        let mut one = |name: &str| {
            let b = ui.button(name);
            ui.add(row, b);
            b
        };
        let never = with_rules.then(|| one("Never"));
        let no = one("Not now");
        let always = with_rules.then(|| one("Always"));
        let yes = one(if with_rules { "This time" } else { "Allow" });
        ui.set_class(yes, "suggested", true);
        Buttons { never, always, no, yes }
    }

    /// None if it was something else, or too fast for a yes.
    pub fn said(&self, id: Id, since: Instant) -> Option<Said> {
        let said = match id {
            _ if id == self.no => Said::No,
            _ if id == self.yes => Said::Yes,
            _ if Some(id) == self.never => Said::Never,
            _ if Some(id) == self.always => Said::Always,
            _ => return None,
        };
        (said == Said::No || since.elapsed() >= TOO_FAST).then_some(said)
    }
}

/// Whatever an app calls itself, the question has to stay readable.
pub fn readable(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(40).collect()
}

struct Asked {
    /// Who wants to know, and what they call it
    asker: (String, i64),
    process: i64,
    what: String,
}

struct Open {
    window: u32,
    asked: Asked,
    subject: Subject,
    buttons: Buttons,
    since: Instant,
}

#[derive(Default)]
pub struct Questions {
    open: Option<Open>,
    waiting: VecDeque<Asked>,
}

impl Questions {
    pub fn window(&self) -> Option<u32> {
        self.open.as_ref().map(|o| o.window)
    }
}

impl Desktop {
    /// What the user has decided about the app that this process belongs to. None if systemb doesn't say.
    pub fn may(&mut self, process: i64, what: &str) -> Result<Option<Subject>> {
        let body = map([("process", process.into()), ("what", what.into())]);
        let Some((v, _)) = soft(self.s.call("systemb", "may", body))? else { return Ok(None) };
        let one = |k| text(&v, k);
        let name = Some(one("name")).filter(|n| !n.trim().is_empty()).unwrap_or("An app".into());
        Ok(Some(Subject { answer: one("answer"), name, kind: one("kind"), of: one("of"), what: what.into() }))
    }

    /// Keep an answer that was meant for good.
    pub fn keep_answer(&mut self, subject: &Subject, said: Said) -> Result<()> {
        let answer = match said {
            Said::Never => "deny",
            Said::Always => "allow",
            _ => return Ok(()),
        };
        let one = |k, v: &str| (k, Value::from(v));
        let body =
            [one("kind", &subject.kind), one("of", &subject.of), one("what", &subject.what), one("answer", answer)];
        soft(self.s.call("systemb", "set-permission", map(body))).map(drop)
    }

    pub fn ask_permission(&mut self, from: String, body: &Value) -> Result<()> {
        let number = |k| body.get(k).and_then(Value::int);
        let asker = (from, number("id").unwrap_or(0));
        let what = text(body, "what");
        let known = ABOUT.iter().any(|(name, ..)| *name == what);
        match number("process") {
            Some(process) if known && self.questions.waiting.len() < MOST => {
                self.questions.waiting.push_back(Asked { asker, process, what });
                self.next_question()
            }
            _ => self.tell_permission(&asker, false),
        }
    }

    /// One at a time, and none on top of one about a picture.
    pub fn next_question(&mut self) -> Result<()> {
        while self.questions.open.is_none() && !self.shots.is_open() {
            let Some(asked) = self.questions.waiting.pop_front() else { break };
            // The last answer may have been for this one, too.
            match self.may(asked.process, &asked.what)? {
                Some(subject) if subject.answer == "ask" => self.show_question(asked, subject)?,
                other => self.tell_permission(&asked.asker, other.is_some_and(|s| s.answer == "allow"))?,
            }
        }
        Ok(())
    }

    /// The user may have decided it elsewhere, such as in Settings.
    pub fn check_question(&mut self) -> Result<()> {
        let Some((process, what)) = self.questions.open.as_ref().map(|o| (o.asked.process, o.asked.what.clone()))
        else {
            return Ok(());
        };
        let Some(answer) = self.may(process, &what)?.map(|s| s.answer).filter(|a| a != "ask") else { return Ok(()) };
        let o = self.questions.open.take().expect("it was there");
        self.s.close(o.window)?;
        self.tell_permission(&o.asked.asker, answer == "allow")?;
        self.next_question()
    }

    fn show_question(&mut self, asked: Asked, subject: Subject) -> Result<()> {
        soft(self.s.call("systemb", "tell-permissions", map([])))?;
        let (_, wants, about) = ABOUT.iter().find(|(name, ..)| *name == asked.what).expect("it was checked");
        let window = self.s.open("Permission", 1, 1)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "question", true);
        let page = ui.column(12.0);
        ui.set_expand(page, true, true);
        ui.add(ui.root(), page);
        let title = ui.text(&format!("Let {} {wants}?", readable(&subject.name)));
        ui.set_class(title, "title", true);
        ui.add(page, title);
        let about = ui.text(about);
        ui.set_class(about, "dim", true);
        ui.add(page, about);
        let end = ui.row(6.0);
        ui.set_align(end, Align::End, Align::Fill);
        ui.add(page, end);
        let buttons = Buttons::new(ui, end, subject.can_be_kept());
        self.questions.open = Some(Open { window, asked, subject, buttons, since: Instant::now() });
        self.place_question(window)
    }

    /// In the middle of the main monitor, over everything.
    pub fn place_question(&mut self, window: u32) -> Result<()> {
        let room = self.clear[0];
        // Nothing has the keyboard's focus: whatever the user is typing must not say yes.
        let ui = self.s.ui(window);
        ui.focus(None);
        let (_, (w, h)) = ui.wanted_size();
        self.s.resize(window, w as u32, h as u32)?;
        let (x, y) = (room.x + (room.w - w as i32) / 2, (room.y + (room.h - h as i32) / 2).max(room.y + GAP));
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })
    }

    pub fn question_action(&mut self, action: Action) -> Result<()> {
        let (Some(o), Action::Clicked(id)) = (&self.questions.open, action) else { return Ok(()) };
        match o.buttons.said(id, o.since) {
            Some(said) => self.end_question(said),
            None => Ok(()),
        }
    }

    pub fn question_key(&mut self, key: Key) -> Result<()> {
        if key == Key::Escape {
            self.end_question(Said::No)
        } else {
            Ok(())
        }
    }

    pub fn end_question(&mut self, said: Said) -> Result<()> {
        let Some(o) = self.questions.open.take() else { return Ok(()) };
        self.s.close(o.window)?;
        self.keep_answer(&o.subject, said)?;
        self.tell_permission(&o.asked.asker, said.allows())?;
        self.next_question()
    }

    /// Whoever asked is gone.
    pub fn forget_questions(&mut self, program: &str) -> Result<()> {
        self.questions.waiting.retain(|a| a.asker.0 != program);
        if let Some(o) = self.questions.open.take_if(|o| o.asked.asker.0 == program) {
            self.s.close(o.window)?;
        }
        self.next_question()
    }

    fn tell_permission(&mut self, (who, id): &(String, i64), allow: bool) -> Result<()> {
        self.s.post(who, "permission-answer", map([("id", (*id).into()), ("allow", allow.into())]))
    }
}

impl Subject {
    pub fn can_be_kept(&self) -> bool {
        !self.kind.is_empty()
    }
}
