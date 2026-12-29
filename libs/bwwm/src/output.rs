// SPDX-License-Identifier: MIT
//! How the compositor hands its screen to a program that shows it somewhere,
//! and gets input back. The program asks for it with `connect-screen`.
//!
//! Pictures are in memory that the compositor allocates, with [`FRAMES`] in a row:
//! 0xXXRRGGBB, without gaps. A frame belongs to the program from [`Show::Frame`]
//! until [`Input::Done`].
//!
//! A program that can put windows together itself, with a graphics card, asks for
//! that with [`Input::Compose`]. Then it gets no frames, but scenes: which part of
//! which window's memory goes where. That memory belongs to other programs, which
//! draw their next picture only after [`Input::Shown`], or [`Input::Seen`] for the
//! monitor that shows most of their window.
use crate::{Area, Gesture, Motion};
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
    /// See [`crate::Event::Locks`]. The keyboard may have lights for them.
    Locks {
        on: u32,
    },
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
    /// The memory of a window, which comes along, is known by this number.
    Buffer {
        number: u32,
    },
    /// The same for memory of the graphics card. The rest says how the picture is
    /// arranged, see [`bwos::gpu::Layout`].
    Lent {
        number: u32,
        layout: [u32; 4],
    },
    /// Please copy the picture in such memory to the shared memory that comes
    /// along. Then make the word after the pixels 1, or 2 if it can't be done.
    /// The compositor waits for this, but not long.
    Read {
        number: u32,
    },
    /// No scene from now on uses this one.
    Forget {
        number: u32,
    },
    /// The pointer looks like this from now on, for a program that shows it itself.
    /// The memory that comes along has the pixels: 0xAARRGGBB, premultiplied.
    /// Without a size there is no memory, and nothing to show.
    Pointer {
        width: u32,
        height: u32,
        /// The point in it that points.
        hot: (u32, u32),
    },
    /// Only for programs that [move the pointer](Input::MovesPointer). From now on it stays in this area, if that has a
    /// size. First of all it moves this far, from wherever the user has it by now. The answer is [`Input::Kept`].
    Keep {
        number: u32,
        area: Area,
        by: (i32, i32),
    },
    /// What to show now, with this many [`Picture`]s in the same message.
    Scene {
        number: u32,
        pictures: u32,
    },
}

/// A part of a [`Show::Scene`]. They come from back to front,
/// on [`BACKGROUND`].
#[stabby::stabby]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    pub buffer: u32,
    /// Changes whenever the pixels do.
    pub version: u32,
    pub x: i32,
    pub y: i32,
    /// The memory begins with this many pixels, without gaps.
    pub width: u32,
    pub height: u32,
    /// Whose picture this is. Zero is the pointer.
    pub window: u32,
    /// The only part that is different from the version before, unless this is an
    /// inlay. Each version is one more than the one before.
    pub changed: Area,
    /// 0xAARRGGBB, premultiplied. If not, the first byte says nothing.
    pub alpha: bool,
    /// See [`crate::Inlay`]. Otherwise there is one picture for each window.
    pub inlay: bool,
}

bw_abi::keep!(struct Picture { buffer, version, x, y, width, height, window, changed, alpha, inlay });

/// Goes up when messages change. A program of another version can't go on with this connection.
pub const VERSION: u32 = 2;

/// The color of a screen without windows.
pub const BACKGROUND: u32 = 0x1b1828;

/// More than a message can hold are never shown.
pub const MAX_PICTURES: usize = bwos::MAX_MESSAGE / size_of::<Words>() - 1;

/// What the program says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Done {
        memory: u32,
        frame: u32,
    },
    /// There is one monitor, with this size.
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
    /// Send scenes if true, and frames if not. In frames is how it begins.
    Compose {
        scenes: bool,
    },
    /// The program shows the pointer itself, as long as neither side of it has more
    /// pixels than this. Then [`Show::Pointer`] says what it looks like, now and
    /// whenever that changes, and it isn't part of the picture. With zero, which is
    /// how it begins, it always is.
    OwnPointer {
        largest: u32,
    },
    /// This scene can be seen everywhere, and the next one may come.
    Shown {
        scene: u32,
    },
    /// For programs with several monitors, which don't show things at the same
    /// time. Such a program took this scene, and the next one may come. Each monitor
    /// shows the last one that was taken, once it can.
    Taken {
        scene: u32,
    },
    /// This monitor shows this scene, or a later one.
    Seen {
        monitor: u32,
        scene: u32,
    },
    /// One of the monitors, and where it is on the screen. They count once the last
    /// of them was said. The first is the main one. Windows stay on the one with the
    /// same id.
    Monitor {
        id: u32,
        number: u32,
        count: u32,
        area: Area,
    },
    /// The program decides itself where the pointer goes when a mouse moves, and says [`Input::Motion`] first. So it
    /// can do what [`Show::Keep`] says. Others only know where the pointer is. Only for compositors that say in their
    /// answer to `connect-screen` that they know this, with `holds`.
    MovesPointer,
    /// What a mouse did, even if the pointer didn't move.
    Motion(Motion),
    /// Only for compositors that say in their answer to `connect-screen` that they know `gestures`.
    Gesture(Gesture),
    /// It did what [`Show::Keep`] with this number says, and places of the pointer from now on count from there.
    Kept {
        number: u32,
    },
}

#[doc(hidden)]
pub type Words = [u32; 12];

/// A message as words.
pub trait Pack: Sized {
    fn pack(&self) -> Words;
    fn unpack(words: Words) -> Option<Self>;
}

impl Pack for Show {
    fn pack(&self) -> Words {
        match *self {
            Show::Memory { number, width, height } => [1, number, width, height, 0, 0, 0, 0, 0, 0, 0, 0],
            Show::Frame { memory, frame } => [2, memory, frame, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            Show::Buffer { number } => [3, number, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            Show::Forget { number } => [4, number, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            Show::Pointer { width, height, hot } => [8, width, height, hot.0, hot.1, 0, 0, 0, 0, 0, 0, 0],
            Show::Scene { number, pictures } => [5, number, pictures, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            Show::Lent { number, layout: [a, b, c, d] } => [6, number, a, b, c, d, 0, 0, 0, 0, 0, 0],
            Show::Locks { on } => [9, on, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            Show::Keep { number, area: a, by } => {
                [10, number, a.x, a.y, a.w, a.h, by.0 as u32, by.1 as u32, 0, 0, 0, 0]
            }
            Show::Read { number } => [7, number, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        }
    }

    fn unpack([kind, a, b, c, d, e, f, g, ..]: Words) -> Option<Show> {
        Some(match kind {
            1 => Show::Memory { number: a, width: b, height: c },
            2 => Show::Frame { memory: a, frame: b },
            3 => Show::Buffer { number: a },
            4 => Show::Forget { number: a },
            5 => Show::Scene { number: a, pictures: b },
            6 => Show::Lent { number: a, layout: [b, c, d, e] },
            7 => Show::Read { number: a },
            9 => Show::Locks { on: a },
            10 => Show::Keep { number: a, area: Area { x: b, y: c, w: d, h: e }, by: (f as i32, g as i32) },
            8 => Show::Pointer { width: a, height: b, hot: (c, d) },
            _ => return None,
        })
    }
}

impl Pack for Picture {
    fn pack(&self) -> Words {
        let Picture { buffer, version, x, y, width, height, alpha, window, inlay, changed: c } = *self;
        let kind = alpha as u32 | (inlay as u32) << 1;
        [buffer, version, x as u32, y as u32, width, height, kind, window, c.x, c.y, c.w, c.h]
    }

    fn unpack([buffer, version, x, y, width, height, kind, window, cx, cy, cw, ch]: Words) -> Option<Picture> {
        let (x, y, changed) = (x as i32, y as i32, Area { x: cx, y: cy, w: cw, h: ch });
        let (alpha, inlay) = (kind & 1 != 0, kind & 2 != 0);
        Some(Picture { buffer, version, x, y, width, height, alpha, window, inlay, changed })
    }
}

impl Pack for Input {
    fn pack(&self) -> Words {
        if let Input::Monitor { id, number, count, area } = *self {
            return [14, number, count, area.x, area.y, area.w, area.h, id, 0, 0, 0, 0];
        }
        if let Input::Motion(m) = *self {
            return [16, m.x as u32, m.y as u32, m.raw_x as u32, m.raw_y as u32, 0, 0, 0, 0, 0, 0, 0];
        }
        if let Input::Gesture(g) = *self {
            let (which, [a, b, c, d]) = g.pack();
            return [18 + which, a, b, c, d, 0, 0, 0, 0, 0, 0, 0];
        }
        let (kind, a, b) = match *self {
            Input::Done { memory, frame } => (1, memory, frame),
            Input::Size { width, height } => (2, width, height),
            Input::Pointer { x, y } => (3, x as u32, y as u32),
            Input::PointerAway => (4, 0, 0),
            Input::Button { button, pressed } => (5, button, pressed as u32),
            Input::Scroll { x, y } => (6, x as u32, y as u32),
            Input::Key { code, pressed } => (7, code, pressed as u32),
            Input::KeysAway => (8, 0, 0),
            Input::Compose { scenes } => (9, scenes as u32, 0),
            Input::Shown { scene } => (10, scene, 0),
            Input::OwnPointer { largest } => (11, largest, 0),
            Input::Taken { scene } => (12, scene, 0),
            Input::Seen { monitor, scene } => (13, monitor, scene),
            Input::MovesPointer => (15, 0, 0),
            Input::Kept { number } => (17, number, 0),
            Input::Monitor { .. } | Input::Motion(_) | Input::Gesture(_) => unreachable!("it was packed above"),
        };
        [kind, a, b, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    fn unpack([kind, a, b, x, y, w, h, id, ..]: Words) -> Option<Input> {
        Some(match kind {
            1 => Input::Done { memory: a, frame: b },
            2 => Input::Size { width: a, height: b },
            3 => Input::Pointer { x: a as i32, y: b as i32 },
            4 => Input::PointerAway,
            5 => Input::Button { button: a, pressed: b != 0 },
            6 => Input::Scroll { x: a as i32, y: b as i32 },
            7 => Input::Key { code: a, pressed: b != 0 },
            8 => Input::KeysAway,
            9 => Input::Compose { scenes: a != 0 },
            10 => Input::Shown { scene: a },
            11 => Input::OwnPointer { largest: a },
            12 => Input::Taken { scene: a },
            13 => Input::Seen { monitor: a, scene: b },
            14 => Input::Monitor { id, number: a, count: b, area: Area { x, y, w, h } },
            15 => Input::MovesPointer,
            16 => Input::Motion(Motion { x: a as i32, y: b as i32, raw_x: x as i32, raw_y: y as i32 }),
            17 => Input::Kept { number: a },
            18..=21 => Input::Gesture(Gesture::unpack(kind - 18, [a, b, x, y])?),
            _ => return None,
        })
    }
}

pub fn encode(message: &impl Pack) -> Vec<u8> {
    message.pack().iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A [`Show::Scene`] with everything in it.
pub fn encode_scene(number: u32, pictures: &[Picture]) -> Vec<u8> {
    let mut all = encode(&Show::Scene { number, pictures: pictures.len() as u32 });
    pictures.iter().for_each(|p| all.extend(encode(p)));
    all
}

fn decode<T: Pack>(bytes: &[u8]) -> Result<T> {
    let mut words = Words::default();
    if bytes.len() == size_of::<Words>() {
        words.iter_mut().zip(bytes.chunks(4)).for_each(|(w, b)| *w = u32::from_le_bytes(b.try_into().unwrap()));
    }
    T::unpack(words).ok_or_else(|| Error::new(ErrorKind::InvalidData, "bad message"))
}

/// A message, what came along, and more of it.
pub type Whole<T> = (T, Option<Handle>, Vec<Picture>);

/// The next message with all its parts. None if there is none yet, and an error
/// if the other side is gone or makes no sense.
pub fn next_whole<T: Pack>(channel: &Channel) -> Result<Option<Whole<T>>> {
    match channel.recv()? {
        Received::Empty => Ok(None),
        Received::Closed => Err(ErrorKind::BrokenPipe.into()),
        Received::Message(bytes, handles) => {
            let (first, rest) = bytes.split_at(bytes.len().min(size_of::<Words>()));
            let pictures = rest.chunks(size_of::<Words>()).map(decode).collect::<Result<_>>()?;
            Ok(Some((decode(first)?, handles.into_iter().next(), pictures)))
        }
    }
}

/// The same, for messages that have no pictures.
pub fn next<T: Pack>(channel: &Channel) -> Result<Option<(T, Option<Handle>)>> {
    match next_whole(channel)? {
        Some((_, _, pictures)) if !pictures.is_empty() => Err(Error::new(ErrorKind::InvalidData, "bad message")),
        m => Ok(m.map(|(message, handle, _)| (message, handle))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Touch;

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
            Input::Compose { scenes: true },
            Input::Shown { scene: 5 },
            Input::OwnPointer { largest: 64 },
            Input::Taken { scene: 5 },
            Input::Seen { monitor: 1, scene: 5 },
            Input::MovesPointer,
            Input::Motion(Motion { x: 1, y: -2, raw_x: 3, raw_y: -4 }),
            Input::Kept { number: 6 },
            Input::Gesture(Gesture::Begin { touch: Touch::Hold, fingers: 3 }),
            Input::Gesture(Gesture::Turn { scale: 5, angle: -6 }),
            Input::Gesture(Gesture::Move(Motion { x: 1, y: -2, raw_x: 3, raw_y: -4 })),
            Input::Gesture(Gesture::End { cancelled: true }),
            Input::Monitor { id: 9, number: 1, count: 2, area: Area { x: 3, y: 4, w: 5, h: 6 } },
        ];
        for i in input {
            a.send(&encode(&i), &[]).unwrap();
            assert_eq!(next::<Input>(&b).unwrap().unwrap().0, i);
        }
        let show = [
            Show::Memory { number: 1, width: 2, height: 3 },
            Show::Frame { memory: 1, frame: 2 },
            Show::Buffer { number: 4 },
            Show::Forget { number: 4 },
            Show::Lent { number: 4, layout: [5, 6, 7, 8] },
            Show::Read { number: 9 },
            Show::Keep { number: 1, area: Area { x: 2, y: 3, w: 4, h: 5 }, by: (-6, 7) },
            Show::Pointer { width: 5, height: 6, hot: (7, 8) },
        ];
        for s in show {
            b.send(&encode(&s), &[]).unwrap();
            assert_eq!(next::<Show>(&a).unwrap().unwrap().0, s);
        }
        let one = Picture {
            buffer: 1,
            version: 2,
            x: -3,
            y: 4,
            width: 5,
            height: 6,
            alpha: true,
            window: 7,
            inlay: true,
            changed: Area { x: 8, y: 9, w: 10, h: 11 },
        };
        let most = vec![one; MAX_PICTURES];
        b.send(&encode_scene(7, &most), &[]).unwrap();
        let (scene, _, pictures) = next_whole::<Show>(&a).unwrap().unwrap();
        assert_eq!(scene, Show::Scene { number: 7, pictures: MAX_PICTURES as u32 });
        assert!(pictures == most);
        assert!(next::<Input>(&b).unwrap().is_none());
        a.send(&[1, 2, 3], &[]).unwrap();
        assert!(next::<Input>(&b).is_err());
        drop(a);
        assert!(next::<Input>(&b).is_err());
    }
}
