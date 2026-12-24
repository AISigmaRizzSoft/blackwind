// SPDX-License-Identifier: MIT
//! How the compositor hands its screen to a program that shows it somewhere,
//! and gets input back. The program asks for it with `connect-screen`.
//!
//! Pictures are in memory that the compositor allocates, with [`FRAMES`] in a row:
//! 0xXXRRGGBB, without gaps. A frame belongs to the program from [`Show::Frame`]
//! until [`Input::Done`].
use bwos::{Channel, Handle, Received};
use std::io::{Error, ErrorKind, Result};

pub const FRAMES: u32 = 3;

/// A window could be made smaller than a desktop can be.
const SMALLEST: (u32, u32) = (320, 200);

/// The size that the screen gets if the program asks for this one.
pub fn possible(width: u32, height: u32) -> (u32, u32) {
    (width.clamp(SMALLEST.0, crate::MAX_SIZE), height.clamp(SMALLEST.1, crate::MAX_SIZE))
}

/// What the compositor says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// The screen has this size now. The new memory comes along, and is known by
    /// this number. Frames of the old one still have to be given back.
    Memory {
        number: u32,
        width: u32,
        height: u32,
    },
    Frame {
        memory: u32,
        frame: u32,
    },
}

/// What the program says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Done {
        memory: u32,
        frame: u32,
    },
    /// The screen should have this size.
    Size {
        width: u32,
        height: u32,
    },
    Pointer {
        x: i32,
        y: i32,
    },
    /// The pointer is elsewhere.
    PointerAway,
    /// 1 is left, 2 middle, 3 right.
    Button {
        button: u32,
        pressed: bool,
    },
    /// 120 is one notch of a wheel; down and right are positive.
    Scroll {
        x: i32,
        y: i32,
    },
    /// An evdev code.
    Key {
        code: u32,
        pressed: bool,
    },
    /// The keyboard is used for something else, so no key is held any more.
    KeysAway,
}

type Words = [u32; 4];

/// A message as four words.
pub trait Pack: Sized {
    fn pack(&self) -> Words;
    fn unpack(words: Words) -> Option<Self>;
}

impl Pack for Show {
    fn pack(&self) -> Words {
        match *self {
            Show::Memory { number, width, height } => [1, number, width, height],
            Show::Frame { memory, frame } => [2, memory, frame, 0],
        }
    }

    fn unpack([kind, a, b, c]: Words) -> Option<Show> {
        Some(match kind {
            1 => Show::Memory { number: a, width: b, height: c },
            2 => Show::Frame { memory: a, frame: b },
            _ => return None,
        })
    }
}

impl Pack for Input {
    fn pack(&self) -> Words {
        match *self {
            Input::Done { memory, frame } => [1, memory, frame, 0],
            Input::Size { width, height } => [2, width, height, 0],
            Input::Pointer { x, y } => [3, x as u32, y as u32, 0],
            Input::PointerAway => [4, 0, 0, 0],
            Input::Button { button, pressed } => [5, button, pressed as u32, 0],
            Input::Scroll { x, y } => [6, x as u32, y as u32, 0],
            Input::Key { code, pressed } => [7, code, pressed as u32, 0],
            Input::KeysAway => [8, 0, 0, 0],
        }
    }

    fn unpack([kind, a, b, _]: Words) -> Option<Input> {
        Some(match kind {
            1 => Input::Done { memory: a, frame: b },
            2 => Input::Size { width: a, height: b },
            3 => Input::Pointer { x: a as i32, y: b as i32 },
            4 => Input::PointerAway,
            5 => Input::Button { button: a, pressed: b != 0 },
            6 => Input::Scroll { x: a as i32, y: b as i32 },
            7 => Input::Key { code: a, pressed: b != 0 },
            8 => Input::KeysAway,
            _ => return None,
        })
    }
}

pub fn encode(message: &impl Pack) -> Vec<u8> {
    message.pack().iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The next message and what came along. None if there is none yet, and an
/// error if the other side is gone or makes no sense.
pub fn next<T: Pack>(channel: &Channel) -> Result<Option<(T, Option<Handle>)>> {
    match channel.recv()? {
        Received::Empty => Ok(None),
        Received::Closed => Err(ErrorKind::BrokenPipe.into()),
        Received::Message(bytes, handles) => {
            let mut words = Words::default();
            if bytes.len() == size_of::<Words>() {
                words.iter_mut().zip(bytes.chunks(4)).for_each(|(w, b)| *w = u32::from_le_bytes(b.try_into().unwrap()));
            }
            let message = T::unpack(words).ok_or_else(|| Error::new(ErrorKind::InvalidData, "bad message"))?;
            Ok(Some((message, handles.into_iter().next())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive() {
        let (a, b) = Channel::pair().unwrap();
        let input = [
            Input::Done { memory: 7, frame: 2 },
            Input::Size { width: 640, height: 400 },
            Input::Pointer { x: -3, y: 9 },
            Input::PointerAway,
            Input::Button { button: 3, pressed: true },
            Input::Scroll { x: 0, y: -120 },
            Input::Key { code: 30, pressed: false },
            Input::KeysAway,
        ];
        for i in input {
            a.send(&encode(&i), &[]).unwrap();
            assert_eq!(next::<Input>(&b).unwrap().unwrap().0, i);
        }
        for s in [Show::Memory { number: 1, width: 2, height: 3 }, Show::Frame { memory: 1, frame: 2 }] {
            b.send(&encode(&s), &[]).unwrap();
            assert_eq!(next::<Show>(&a).unwrap().unwrap().0, s);
        }
        assert!(next::<Input>(&b).unwrap().is_none());
        a.send(&[1, 2, 3], &[]).unwrap();
        assert!(next::<Input>(&b).is_err());
        drop(a);
        assert!(next::<Input>(&b).is_err());
    }
}
