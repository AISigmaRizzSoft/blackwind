// SPDX-License-Identifier: MIT
//! Small pictures in one color, for widgets.
use knight::{Align, Id, Image, Ui};

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Symbol {
    Speaker,
    SpeakerOff,
    Microphone,
    MicrophoneOff,
    More,
    Sliders,
    Tiles,
    Moon,
    Camera,
    Clipboard,
    Gear,
    Pencil,
    Lock,
    Restart,
    Leave,
    Move,
    Text,
    Rectangle,
    Ellipse,
    Arrow,
    Line,
    Pixels,
    Save,
    Undo,
    Redo,
    History,
    Eyedropper,
    Check,
    Cross,
    Never,
    Menu,
    Search,
    Palette,
    Monitor,
    Keyboard,
    Plug,
    Session,
    Keys,
    Window,
    Apps,
}

impl Symbol {
    #[rustfmt::skip]
    pub const ALL: [Symbol; 40] = {
        use Symbol::*;
        [Speaker, SpeakerOff, Microphone, MicrophoneOff, More, Sliders, Tiles, Moon, Camera, Clipboard, Gear, Pencil, Lock, Restart, Leave,
         Move, Text, Rectangle, Ellipse, Arrow, Line, Pixels, Save, Undo, Redo, History, Eyedropper, Check, Cross, Never,
         Menu, Search, Palette, Monitor, Keyboard, Plug, Session, Keys, Window, Apps]
    };

    /// In white, and larger than it is shown.
    fn draw(self) -> Image {
        crate::widgets::draw_symbol(self as u32)
    }

    /// A widget that shows it, in the color that the style sheet gives to the class `symbol` as `image-color`.
    pub fn show(self, ui: &mut Ui, size: f32) -> Id {
        let id = ui.image(self.draw(), size, size);
        ui.set_class(id, "symbol", true);
        ui.set_align(id, Align::Center, Align::Center);
        id
    }
}
