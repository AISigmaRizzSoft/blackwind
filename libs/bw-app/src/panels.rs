// SPDX-License-Identifier: MIT
//! The panels of the desktop and what is on them, as data. In a file:
//!
//! ```yaml
//! panels:
//!   - {edge: bottom, length: full, parts: [launcher, windows, tray, clock, session]}
//!   - {edge: left, length: fit, hides: true, parts: [{app: foot}, space]}
//! ```
/// More than this isn't a desktop but a mistake.
pub const MAX_PANELS: usize = 8;
pub const MAX_PARTS: usize = 32;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// The button that opens the launcher.
    Launcher,
    /// A button for every window.
    Windows,
    Clock,
    /// Settings, editing the panels, logging out.
    Session,
    /// Takes what is left on the panel, to push others apart.
    Space,
    /// Small icons of apps that are running, maybe without a window.
    Tray,
    /// Starts an app, by its id.
    App(String),
}

impl Part {
    /// Those that need nothing else, with their names in files.
    pub const PLAIN: [(&str, Part); 6] = [
        ("launcher", Part::Launcher),
        ("windows", Part::Windows),
        ("clock", Part::Clock),
        ("session", Part::Session),
        ("space", Part::Space),
        ("tray", Part::Tray),
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub edge: Edge,
    /// Along the whole edge, or only as long as its parts need, in the middle.
    pub full: bool,
    /// Only shows while the pointer is at its edge. Windows get its place.
    pub hides: bool,
    pub parts: Vec<Part>,
}

/// What a new user gets.
pub fn standard() -> Vec<Panel> {
    let parts = vec![Part::Launcher, Part::Windows, Part::Tray, Part::Clock, Part::Session];
    vec![Panel { edge: Edge::Bottom, full: true, hides: false, parts }]
}

pub fn has_room(panels: &[Panel]) -> bool {
    panels.len() < MAX_PANELS
}

impl Panel {
    pub fn has_room(&self) -> bool {
        self.parts.len() < MAX_PARTS
    }
}
