// SPDX-License-Identifier: MIT
//! What has to be drawn again, so that nothing else is.
use crate::output::Picture;
use crate::Area;
use bwos::paint::Place;

/// Parts of the screen that look different now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub everywhere: bool,
    /// They may overlap.
    pub places: Vec<Place>,
}

#[doc(hidden)]
#[macro_export]
macro_rules! change_functions {
    ([$($then:tt)*] $($from:ident)?) => {
        $($then)*! {
        $($from,)? ChangeFunctions, $crate::abi::functions().changes;
        /// See [`Changes::between`].
        fn between(old: [$crate::output::Picture], new: [$crate::output::Picture]) -> $crate::changes::Changes;
        /// See [`Changes::within`].
        fn within(changes: $crate::changes::Changes, width: u32, height: u32) -> Vec<bwos::paint::Place>;
        /// Which part of a window's memory will be different with these pixels at this
        /// place. The window has lines of this width. None if there is no difference.
        fn difference(memory: bwos::SharedMemory, width: usize, at: $crate::Area, pixels: [u32])
            -> Option<$crate::Area>;
        /// Windows with two buffers draw in the one at the back. It lacks what changed
        /// last, which this copies from the one in front. Then comes [`write`].
        fn catch_up(front: bwos::SharedMemory, back: bwos::SharedMemory, width: usize, behind: $crate::Area) -> ();
        /// Put the part that changes there, out of the pixels for this place.
        fn write(back: bwos::SharedMemory, width: usize, changed: $crate::Area, at: $crate::Area, pixels: [u32]) -> ();
        }
    };
}
change_functions!([bw_abi::functions]);

impl Changes {
    pub fn everywhere() -> Changes {
        Changes { everywhere: true, places: vec![] }
    }

    pub fn is_empty(&self) -> bool {
        !self.everywhere && self.places.is_empty()
    }

    /// The parts of a screen with this size.
    pub fn within(&self, width: u32, height: u32) -> Vec<Place> {
        within(self.clone(), width, height)
    }

    /// From one scene to the next.
    pub fn between(old: &[Picture], new: &[Picture]) -> Changes {
        between(old, new)
    }
}

impl Picture {
    pub fn place(&self) -> Place {
        Place { x: self.x, y: self.y, width: self.width, height: self.height }
    }

    /// Whether a monitor there shows any of it.
    pub fn is_on(&self, a: Area) -> bool {
        let meets = |at: i32, size: u32, from: u32, room: u32| {
            (at as i64) < from as i64 + room as i64 && at as i64 + size as i64 > from as i64
        };
        meets(self.x, self.width, a.x, a.w) && meets(self.y, self.height, a.y, a.h)
    }

    /// Whether only [`Picture::changed`] is different from that version.
    pub fn follows(&self, version: u32) -> bool {
        !self.inlay && self.version == version.wrapping_add(1)
    }
}
