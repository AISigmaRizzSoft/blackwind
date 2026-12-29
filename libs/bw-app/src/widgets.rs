// SPDX-License-Identifier: MIT
//! The widgets of the desktop, as data. The same ones go on panels and into the quick settings. In a file:
//!
//! ```yaml
//! quick-settings: [tiling, dark, lock, {audio: speaker}, {audio: microphone}, {app: foot}]
//! ```
//!
//! Some can look different. The user can choose that, or else it depends on how much room there is.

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
    /// Starts an app, by its id.
    App(String),
}

/// How a widget can look, by its name in files and for the user.
pub type Variant = (&'static str, &'static str);

const CLOCKS: [Variant; 3] = [("time", "Time"), ("date", "Date and time"), ("large", "Large")];
const AUDIO: [Variant; 3] = [("speaker", "Speaker"), ("microphone", "Microphone"), ("both", "Both, in a popup")];
const BUTTONS: [Variant; 2] = [("icon", "Icon"), ("name", "With its name")];

impl Kind {
    /// Those that need nothing else, with their names in files.
    pub const PLAIN: [(&str, Kind); 18] = [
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
            Kind::Audio | Kind::App(_) => false,
        }
    }

    /// The quick settings can't open themselves, and are gone as soon as the user turns to a window.
    pub fn fits_hub(&self) -> bool {
        !matches!(self, Kind::Hub | Kind::Windows)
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
