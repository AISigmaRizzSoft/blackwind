// SPDX-License-Identifier: MIT
//! The panels of the desktop and what is on them, as data. In a file:
//!
//! ```yaml
//! panels:
//!   - {edge: bottom, length: full, parts: [launcher, windows, clock, session]}
//!   - {edge: left, length: fit, parts: [{app: foot}, space]}
//! ```
use crate::settings::quote;
use yaml_rust2::Yaml;

/// More than this isn't a desktop but a mistake.
const MAX_PANELS: usize = 8;
const MAX_PARTS: usize = 32;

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
    /// Starts an app, by its id.
    App(String),
}

impl Part {
    /// Those that need nothing else, with their names in files.
    pub const PLAIN: [(&str, Part); 5] = [
        ("launcher", Part::Launcher),
        ("windows", Part::Windows),
        ("clock", Part::Clock),
        ("session", Part::Session),
        ("space", Part::Space),
    ];

    fn parse(y: &Yaml) -> Option<Part> {
        if let Some(id) = y["app"].as_str().filter(|id| !id.is_empty()) {
            return Some(Part::App(id.into()));
        }
        Part::PLAIN.into_iter().find(|(n, _)| y.as_str() == Some(n)).map(|(_, p)| p)
    }

    fn write(&self) -> String {
        match self {
            Part::App(id) => format!("{{app: {}}}", quote(id)),
            plain => Part::PLAIN.iter().find(|(_, p)| p == plain).map_or("", |(n, _)| n).into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub edge: Edge,
    /// Along the whole edge, or only as long as its parts need, in the middle.
    pub full: bool,
    pub parts: Vec<Part>,
}

/// What a new user gets.
pub fn standard() -> Vec<Panel> {
    let parts = vec![Part::Launcher, Part::Windows, Part::Clock, Part::Session];
    vec![Panel { edge: Edge::Bottom, full: true, parts }]
}

/// None if this isn't a list. Skips what it doesn't know, so that versions can
/// share a file.
pub(crate) fn parse(y: &Yaml) -> Option<Vec<Panel>> {
    let panel = |y: &Yaml| {
        let edge = Edge::ALL.into_iter().find(|e| y["edge"].as_str() == Some(e.name()))?;
        let parts = y["parts"].as_vec().map(Vec::as_slice).unwrap_or_default();
        let parts = parts.iter().filter_map(Part::parse).take(MAX_PARTS).collect();
        Some(Panel { edge, full: y["length"].as_str() != Some("fit"), parts })
    };
    Some(y.as_vec()?.iter().filter_map(panel).take(MAX_PANELS).collect())
}

pub(crate) fn write(panels: &[Panel]) -> String {
    if panels.is_empty() {
        return "panels: []\n".into();
    }
    let line = |p: &Panel| {
        let parts: Vec<String> = p.parts.iter().map(Part::write).collect();
        let length = if p.full { "full" } else { "fit" };
        format!("  - {{edge: {}, length: {length}, parts: [{}]}}\n", p.edge.name(), parts.join(", "))
    };
    "panels:\n".to_string() + &panels.iter().map(line).collect::<String>()
}

pub fn has_room(panels: &[Panel]) -> bool {
    panels.len() < MAX_PANELS
}

impl Panel {
    pub fn has_room(&self) -> bool {
        self.parts.len() < MAX_PARTS
    }
}
