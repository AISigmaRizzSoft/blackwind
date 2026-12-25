// SPDX-License-Identifier: MIT
//! Puts scenes together, for programs that show the screen. See
//! [`Input::Compose`](crate::output::Input::Compose).
use crate::{abi, Area};
use bw_abi::Wired;
use bwos::gpu::{GraphicsMemory, Layout, RenderDevice};
use bwos::Handle;
use std::io::Result;

/// The graphics card, with several canvases that take turns.
pub struct Card {
    /// In the shared library
    raw: *mut (),
    /// What is drawn on, to show it somewhere. As sources, they are readable once the card has finished. There are none
    /// if the processor draws.
    pub canvases: Vec<GraphicsMemory>,
}

#[doc(hidden)]
#[macro_export]
macro_rules! card_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? CardFunctions, Card, $crate::abi::functions().card;
        fn name[&]() -> String;
        /// Some for each of these monitors.
        fn make_canvases[&mut](monitors: [$crate::Area]) -> std::io::Result<()>;
        /// The memory of a canvas. None after the last one, or if the processor draws.
        fn canvas[&](number: usize) -> std::io::Result<Option<$crate::scene::Shared>>;
        /// For the messages that are about memory. Others do nothing.
        fn buffer[&mut](show: $crate::output::Show, handle: Option<bw_abi::Given>) -> std::io::Result<()>;
        /// What to draw next, and its number.
        fn set_scene[&mut](number: u32, pictures: [$crate::output::Picture]) -> ();
        /// The number of the scene that would be drawn next. It won't be any more.
        fn take_scene[&mut]() -> Option<u32>;
        /// Draw the next scene, if there is one and room for it. Returns on which canvas. For a single monitor.
        fn draw[&mut]() -> std::io::Result<Option<usize>>;
        /// Take the next scene, if there is one, for all monitors to show from now on. Returns its number.
        fn take[&mut]() -> std::io::Result<Option<u32>>;
        /// Draw the scene that was taken last for this monitor, if that shows something else and there is room.
        fn draw_for[&mut](monitor: usize) -> std::io::Result<Option<usize>>;
        /// The number of the scene that was drawn last for a monitor, once, for when it can be seen. The same if
        /// there was nothing to draw, as the monitor shows it already.
        fn take_drawn[&mut](monitor: usize) -> Option<u32>;
        /// This canvas isn't being shown any more.
        fn give_back[&mut](canvas: usize) -> ();
        /// What is on a canvas. Waits for the card, so this is for tests.
        fn pixels[&](canvas: usize) -> bw_abi::Pixels;
        }
    };
}
card_functions!([bw_abi::table]);

/// The handle of graphics memory and how it is arranged
#[stabby::stabby]
pub struct Shared {
    handle: i64,
    layout: [u64; 4],
}

impl Shared {
    pub fn new(handle: Handle, layout: Layout) -> Shared {
        Shared { handle: Handle::give(handle), layout: Layout::give(layout) }
    }
}
bw_abi::as_they_are!(Shared);

impl Drop for Card {
    fn drop(&mut self) {
        (abi::functions().drop_card)(self.raw)
    }
}

impl Card {
    /// It has one small canvas at first, to try things with. If it is for a
    /// monitor, that can show the canvases.
    pub fn new(device: RenderDevice, for_monitor: bool) -> Result<Card> {
        Card::open(device.path().as_os_str().as_encoded_bytes(), for_monitor)
    }

    /// The processor does what a card would.
    pub fn without_card() -> Result<Card> {
        Card::open(&[], false)
    }

    fn open(path: &[u8], for_monitor: bool) -> Result<Card> {
        let raw = (abi::functions().new_card)(path.into(), for_monitor).result()?;
        let mut card = Card { raw, canvases: vec![] };
        card.find_canvases()?;
        Ok(card)
    }

    fn find_canvases(&mut self) -> Result<()> {
        while let Some(c) = self.canvas(self.canvases.len())? {
            self.canvases.push(GraphicsMemory::receive(Handle::keep(c.handle), Layout::keep(c.layout))?);
        }
        Ok(())
    }

    /// Something new to draw on. What was drawn before is gone.
    pub fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        self.arrange(&[Area { x: 0, y: 0, w: size.0, h: size.1 }])
    }

    /// The same for several monitors. The canvases come in the same order, [`FRAMES`](crate::output::FRAMES) for each.
    pub fn arrange(&mut self, monitors: &[Area]) -> Result<()> {
        self.canvases.clear();
        self.make_canvases(monitors)?;
        self.find_canvases()
    }
}
