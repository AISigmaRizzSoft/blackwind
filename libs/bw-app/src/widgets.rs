// SPDX-License-Identifier: MIT
//! The widgets of the desktop, as data. The same ones go on panels and into the quick settings. In a file:
//!
//! ```yaml
//! quick-settings: [tiling, dark, lock, {audio: speaker}, {audio: microphone}, {app: foot}]
//! ```
//!
//! Those on the desktop and on the lock screen have a place, too, in thousandths of the way from the left to the right
//! and from the top to the bottom, so that they stay on a monitor of any size:
//!
//! ```yaml
//! desktop-widgets:
//!   - {widget: {clock: large}, at: [1000, 0], monitor: all}
//! ```
//!
//! Some can look different. The user can choose that, or else it depends on how much room there is.

use crate::panels::On;

/// What a widget is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The button that opens the launcher.
    Launcher,
    /// A button for every window that is on this monitor now, and for those on monitors
    /// without such a list.
    Windows,
    Clock,
    /// Settings, editing the panels, logging out.
    Session,
    /// Takes what is left on a panel, to push others apart. In the quick settings, it is as large as a small widget.
    Space,
    /// Small icons of apps that are running, maybe without a window.
    Tray,
    /// A number for each workspace of the monitor, to go there.
    Workspaces,
    /// Setup-specific PipeWire volume control.
    Audio,
    /// The button that opens the quick settings.
    Hub,
    /// Whether windows on this workspace are tiles.
    Tiling,
    /// Whether everything is dark.
    Dark,
    Screenshot,
    /// What was copied before.
    History,
    Settings,
    /// Changes where widgets are.
    Edit,
    Lock,
    /// Go on as the installed version.
    Restart,
    LogOut,
    /// Where the password goes, on the lock screen. It is there exactly once.
    Password,
    /// Starts an app, by its id.
    App(String),
}

#[doc(hidden)]
#[macro_export]
macro_rules! widget_functions {
    ([$($then:tt)*] $($from:ident)?) => {
        $($then)*! {
        $($from,)? WidgetFunctions, $crate::abi::functions().widgets;
        /// See [`crate::symbols::Symbol::draw`].
        fn draw_symbol(number: u32) -> $crate::Image;
        /// See [`crate::sound::Device::read`]. The percentage, and 1 if it is muted
        fn read_volume(device: u32) -> Option<(u32, u32)>;
        fn set_volume(device: u32, percent: u32) -> ();
        fn toggle_mute(device: u32) -> ();
        }
    };
}
widget_functions!([bw_abi::functions]);

/// How a widget can look, by its name in files and for the user.
pub type Variant = (&'static str, &'static str);

const CLOCKS: [Variant; 3] = [("time", "Time"), ("date", "Date and time"), ("large", "Large")];
const AUDIO: [Variant; 3] = [("speaker", "Speaker"), ("microphone", "Microphone"), ("both", "Both, in a popup")];
const BUTTONS: [Variant; 2] = [("icon", "Icon"), ("name", "With its name")];

impl Kind {
    /// Those that need nothing else, with their names in files.
    pub const PLAIN: [(&str, Kind); 19] = [
        ("launcher", Kind::Launcher),
        ("windows", Kind::Windows),
        ("clock", Kind::Clock),
        ("session", Kind::Session),
        ("space", Kind::Space),
        ("tray", Kind::Tray),
        ("workspaces", Kind::Workspaces),
        ("audio", Kind::Audio),
        ("quick-settings", Kind::Hub),
        ("tiling", Kind::Tiling),
        ("dark", Kind::Dark),
        ("screenshot", Kind::Screenshot),
        ("history", Kind::History),
        ("settings", Kind::Settings),
        ("edit", Kind::Edit),
        ("lock", Kind::Lock),
        ("restart", Kind::Restart),
        ("log-out", Kind::LogOut),
        ("password", Kind::Password),
    ];

    /// The ways in which it can look, if there are several.
    pub fn variants(&self) -> &'static [Variant] {
        match self {
            Kind::Clock => &CLOCKS,
            Kind::Audio => &AUDIO,
            kind if kind.is_button() => &BUTTONS,
            _ => &[],
        }
    }

    /// It has an icon, and does one thing when it is clicked.
    pub fn is_button(&self) -> bool {
        match self {
            Kind::Session | Kind::Hub | Kind::Tiling | Kind::Dark | Kind::Screenshot | Kind::History => true,
            Kind::Settings | Kind::Edit | Kind::Lock | Kind::Restart | Kind::LogOut => true,
            Kind::Launcher | Kind::Windows | Kind::Clock | Kind::Space | Kind::Tray | Kind::Workspaces => false,
            Kind::Audio | Kind::Password | Kind::App(_) => false,
        }
    }

    pub fn fits_panel(&self) -> bool {
        *self != Kind::Password
    }

    /// The quick settings can't open themselves, and are gone as soon as the user turns to a window.
    pub fn fits_hub(&self) -> bool {
        !matches!(self, Kind::Hub | Kind::Windows | Kind::Password)
    }

    /// Everything has its own place there, so there is nothing to push apart.
    pub fn fits_desktop(&self) -> bool {
        !matches!(self, Kind::Space | Kind::Password)
    }

    /// Whether this may be on the lock screen, where anyone can see and use it. New ones aren't until somebody has
    /// thought about that: nothing there may show what the user has or does, or change more than for the moment.
    pub fn is_safe_locked(&self) -> bool {
        matches!(self, Kind::Clock | Kind::Audio | Kind::Password)
    }
}

/// One of them, somewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Widget {
    pub kind: Kind,
    /// Its place in [`Kind::variants`]. None to go by the room.
    pub variant: Option<u8>,
}

impl Widget {
    /// The variant's name in files
    pub fn variant_name(&self) -> Option<&'static str> {
        Some(self.kind.variants().get(self.variant? as usize)?.0)
    }

    /// Look like this, or go by the room if there is no such variant.
    pub fn with(mut self, name: &str) -> Widget {
        self.variant = self.kind.variants().iter().position(|(n, _)| *n == name).map(|i| i as u8);
        self
    }
}

impl From<Kind> for Widget {
    fn from(kind: Kind) -> Widget {
        Widget { kind, variant: None }
    }
}

/// What a new user has in the quick settings.
pub fn standard_hub() -> Vec<Widget> {
    let small = [Kind::Tiling, Kind::Dark, Kind::Screenshot, Kind::Settings, Kind::Lock, Kind::LogOut];
    let audio = ["speaker", "microphone"].map(|v| Widget::from(Kind::Audio).with(v));
    small.map(Widget::from).into_iter().chain(audio).collect()
}

/// Of a way across the screen
pub const WHOLE: i32 = 1000;

/// A widget with a place of its own, on the desktop or the lock screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub widget: Widget,
    pub monitor: On,
    /// How far to the right and down, in thousandths of the room that it leaves
    pub at: (i32, i32),
}

impl Placed {
    pub fn new(widget: Widget, at: (i32, i32)) -> Placed {
        Placed { widget, monitor: On::Main, at }
    }

    /// Its top left corner in a room of this size, for its own size.
    pub fn corner(&self, room: (i32, i32), size: (i32, i32)) -> (i32, i32) {
        let one = |at: i32, room: i32, size: i32| (at.clamp(0, WHOLE) * (room - size).max(0) + WHOLE / 2) / WHOLE;
        (one(self.at.0, room.0, size.0), one(self.at.1, room.1, size.1))
    }
}

/// The place for something with its corner here. Near an edge or the middle, it is exactly there.
pub fn place_for(corner: (i32, i32), room: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    const NEAR: i32 = 12;
    let one = |at: i32, room: i32, size: i32| {
        let most = (room - size).max(1);
        let near =
            [0, most / 2, most].into_iter().zip([0, WHOLE / 2, WHOLE]).find(|(there, _)| (at - there).abs() <= NEAR);
        near.map_or_else(|| (at.clamp(0, most) * WHOLE + most / 2) / most, |(_, place)| place)
    };
    (one(corner.0, room.0, size.0), one(corner.1, room.1, size.1))
}

/// What a new user has on the lock screen.
pub fn standard_lock() -> Vec<Placed> {
    let all = |widget: Widget, down: i32| Placed { monitor: On::All, ..Placed::new(widget, (WHOLE / 2, down)) };
    vec![all(Kind::Clock.into(), 240), all(Kind::Password.into(), 700)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places() {
        let (room, size) = ((1000, 600), (200, 100));
        let at = |x, y| Placed::new(Kind::Clock.into(), place_for((x, y), room, size));
        // Exactly there again, or where it was near to.
        for (from, to) in
            [((300, 123), (300, 123)), ((5, 495), (0, 500)), ((409, 240), (400, 250)), ((-50, 900), (0, 500))]
        {
            let corner = at(from.0, from.1).corner(room, size);
            assert!((corner.0 - to.0).abs() <= 1 && (corner.1 - to.1).abs() <= 1, "{from:?} {corner:?}");
        }
        // On a smaller screen it is still inside, and at the start if it doesn't fit.
        assert_eq!(at(800, 500).corner((300, 100), size), (100, 0));
        assert_eq!(at(800, 500).corner((100, 50), size), (0, 0));
    }

    #[test]
    fn the_lock_screen_has_little() {
        let safe: Vec<_> = Kind::PLAIN.into_iter().filter(|(_, k)| k.is_safe_locked()).map(|(name, _)| name).collect();
        assert_eq!(safe, ["clock", "audio", "password"]);
        assert!(!Kind::App("x".into()).is_safe_locked());
        assert!(standard_lock().iter().all(|p| p.widget.kind.is_safe_locked()));
    }
}
