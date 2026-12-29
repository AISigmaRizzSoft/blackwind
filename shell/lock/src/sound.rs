// SPDX-License-Identifier: MIT
//! Reads and changes how loud things are, in a thread: that waits for another program, and nothing may keep the user
//! from typing the password.
use bw_app::sound::{Change, Device, Volume};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// How often to look whether something else has changed it.
const AGAIN: Duration = Duration::from_secs(5);
/// And whether an answer has come. After a while, only seldom.
const SOON: Duration = Duration::from_millis(50);
const LATE: Duration = Duration::from_secs(1);

/// By the numbers of the devices
type Volumes = [Option<Volume>; 2];
type Question = Option<(Device, Change)>;

pub struct Sound {
    questions: Sender<Question>,
    /// To how many of them, and how loud it is after that
    answers: Receiver<(usize, Volumes)>,
    /// How many have no answer yet
    open: usize,
    asked: Instant,
    /// The slider that the user has moved since the last answer: its window, and what it is for
    pub moving: Option<(u32, Device)>,
}

impl Sound {
    pub fn start() -> Sound {
        let (questions, asked) = channel::<Question>();
        let (tell, answers) = channel();
        // It ends when this is dropped.
        std::thread::spawn(move || {
            while let Ok(first) = asked.recv() {
                // A slider that is being moved asks faster than this is done, so only the last of those counts.
                let all: Vec<_> = std::iter::once(first).chain(asked.try_iter()).collect();
                for (i, question) in all.iter().enumerate() {
                    let Some((device, change)) = *question else { continue };
                    let next = all[i + 1..].iter().flatten().find(|(d, _)| *d == device);
                    if !matches!((change, next), (Change::Percent(_), Some((_, Change::Percent(_))))) {
                        device.apply(change);
                    }
                }
                if tell.send((all.len(), [Device::Speaker, Device::Microphone].map(Device::read))).is_err() {
                    return;
                }
            }
        });
        let mut new = Sound { questions, answers, open: 0, asked: Instant::now(), moving: None };
        new.ask(None);
        new
    }

    /// Change something, or only look.
    pub fn ask(&mut self, question: Question) {
        self.open += self.questions.send(question).is_ok() as usize;
        self.asked = Instant::now();
    }

    /// The answer to the last question, once it is there
    pub fn hear(&mut self) -> Option<Volumes> {
        let mut last = None;
        for (count, volumes) in self.answers.try_iter() {
            self.open -= count;
            last = Some(volumes);
        }
        if self.open == 0 && last.is_none() && self.asked.elapsed() >= AGAIN {
            self.ask(None);
        }
        last.filter(|_| self.open == 0)
    }

    /// When to call [`Sound::hear`] again
    pub fn due(&self) -> Duration {
        match self.asked.elapsed() {
            passed if self.open == 0 => AGAIN.saturating_sub(passed),
            passed if passed < LATE => SOON,
            _ => LATE,
        }
    }
}
