// SPDX-License-Identifier: MIT
//! The panels of the desktop and what is on them, as data. In a file:
//!
//! ```yaml
//! panels:
//!   - {edge: bottom, length: full, parts: [launcher, workspaces, windows, tray, {clock: time}, quick-settings]}
//!   - {edge: left, monitor: all, length: fit, hides: true, parts: [{app: foot}, space]}
//! ```
use crate::widgets::{Kind, Widget};

/// More than this isn't a desktop but a mistake.
pub const MAX_PANELS: usize = 8;
/// On a panel, in the quick settings, on the desktop, and on the lock screen
pub const MAX_WIDGETS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    pub fn name(self) -> &'static str {
        match self {
            Edge::Top => "top",
            Edge::Bottom => "bottom",
            Edge::Left => "left",
            Edge::Right => "right",
        }
    }

    /// As the compositor has it.
    pub fn bit(self) -> u32 {
        match self {
            Edge::Top => bw_native::TOP,
            Edge::Bottom => bw_native::BOTTOM,
            Edge::Left => bw_native::LEFT,
            Edge::Right => bw_native::RIGHT,
        }
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

/// Which monitors a panel is on.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum On {
    #[default]
    Main,
    All,
    /// The one with this name, such as `HDMI-A-1`.
    Only(String),
}

impl On {
    /// As it is in files.
    pub fn name(&self) -> &str {
        match self {
            On::Main => "main",
            On::All => "all",
            On::Only(name) => name,
        }
    }

    pub fn named(name: &str) -> On {
        match name {
            "main" | "" => On::Main,
            "all" => On::All,
            name => On::Only(name.into()),
        }
    }

    /// The numbers of those that it is, of monitors with these ids.
    pub fn of(&self, ids: &[u32]) -> Vec<usize> {
        match self {
            On::Main => vec![0],
            On::All => (0..ids.len()).collect(),
            On::Only(name) => ids.iter().position(|id| *id == bw_native::monitors::id_of(name)).into_iter().collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub edge: Edge,
    pub monitor: On,
    /// Along the whole edge, or only as long as its widgets need, in the middle.
    pub full: bool,
    /// Only shows while the pointer is at its edge. Windows get its place.
    pub hides: bool,
    pub widgets: Vec<Widget>,
}

/// What a new user gets.
pub fn standard() -> Vec<Panel> {
    let kinds = [Kind::Launcher, Kind::Workspaces, Kind::Windows, Kind::Tray, Kind::Audio, Kind::Clock, Kind::Hub];
    let widgets = kinds.map(Widget::from).into();
    vec![Panel { edge: Edge::Bottom, monitor: On::Main, full: true, hides: false, widgets }]
}

pub fn has_room(panels: &[Panel]) -> bool {
    panels.len() < MAX_PANELS
}

impl Panel {
    pub fn has_room(&self) -> bool {
        self.widgets.len() < MAX_WIDGETS
    }
}
