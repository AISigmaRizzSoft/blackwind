// SPDX-License-Identifier: MIT
//! The pictures that layers send.
use bw_abi::{In, Keep, Out, State};
use bwos::gpu::GraphicsMemory;
use bwos::SharedMemory;
use std::cell::RefCell;

pub enum Memory {
    /// Lines without gaps, as many as the window has.
    Shared(SharedMemory),
    /// From the graphics card, for the program that shows the screen.
    Lent(GraphicsMemory, RefCell<Option<SharedMemory>>),
}

impl Memory {
    pub fn lent(memory: GraphicsMemory) -> Memory {
        Memory::Lent(memory, RefCell::default())
    }

    /// Words that we have room for.
    pub fn words(&self) -> usize {
        match self {
            Memory::Shared(m) => m.words(),
            Memory::Lent(..) => 0,
        }
    }

    /// Graphics memory that only drivers can read, which we don't have.
    pub fn is_closed(&self) -> bool {
        matches!(self, Memory::Lent(m, _) if !m.is_readable())
    }

    /// A copy of such memory, for a while.
    pub fn set_copy(&self, copy: Option<SharedMemory>) {
        if let Memory::Lent(_, c) = self {
            *c.borrow_mut() = copy;
        }
    }

    /// Part of a line, of a picture with this width. Black if it can't be read.
    pub fn line(&self, width: usize, x: usize, y: usize, to: &mut [u32]) {
        match self {
            Memory::Shared(m) => m.copy_out(y * width + x, to),
            Memory::Lent(m, copy) => match &*copy.borrow() {
                Some(c) => c.copy_out(y * width + x, to),
                None => {
                    if m.read(x, [(y, &mut *to)].into_iter()).is_err() {
                        to.fill(0xff00_0000);
                    }
                }
            },
        }
    }
}

impl Keep for Memory {
    fn write(&self, out: &mut Out) -> State {
        match self {
            Memory::Shared(m) => State::List(vec![State::Number(0), m.write(out)]),
            Memory::Lent(m, _) => State::List(vec![State::Number(1), Keep::write(m, out)]),
        }
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        match state.list()? {
            [State::Number(0), m] => Ok(Memory::Shared(Keep::read(m, from)?)),
            [State::Number(1), m] => Ok(Memory::lent(Keep::read(m, from)?)),
            _ => Err("not a buffer".into()),
        }
    }
}
