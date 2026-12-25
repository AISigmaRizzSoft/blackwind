// SPDX-License-Identifier: MIT
//! Panels in files.
use crate::settings::quote;
use interface::panels::{Edge, On, Panel, Part, MAX_PANELS, MAX_PARTS};
use yaml_rust2::Yaml;

fn parse_part(y: &Yaml) -> Option<Part> {
    if let Some(id) = y["app"].as_str().filter(|id| !id.is_empty()) {
        return Some(Part::App(id.into()));
    }
    Part::PLAIN.into_iter().find(|(n, _)| y.as_str() == Some(n)).map(|(_, p)| p)
}

fn write_part(part: &Part) -> String {
    match part {
        Part::App(id) => format!("{{app: {}}}", quote(id)),
        plain => Part::PLAIN.iter().find(|(_, p)| p == plain).map_or("", |(n, _)| n).into(),
    }
}

/// None if this isn't a list. Skips what it doesn't know, so that versions can
/// share a file.
pub(crate) fn parse(y: &Yaml) -> Option<Vec<Panel>> {
    let panel = |y: &Yaml| {
        let edge = Edge::ALL.into_iter().find(|e| y["edge"].as_str() == Some(e.name()))?;
        let parts = y["parts"].as_vec().map(Vec::as_slice).unwrap_or_default();
        let parts = parts.iter().filter_map(parse_part).take(MAX_PARTS).collect();
        Some(Panel {
            edge,
            monitor: On::named(y["monitor"].as_str().unwrap_or_default()),
            full: y["length"].as_str() != Some("fit"),
            hides: y["hides"].as_bool() == Some(true),
            parts,
        })
    };
    Some(y.as_vec()?.iter().filter_map(panel).take(MAX_PANELS).collect())
}

/// Next to the clock, or where there is most likely room for it.
pub(crate) fn add_tray(panels: &mut [Panel]) {
    if panels.iter().any(|p| p.parts.contains(&Part::Tray)) {
        return;
    }
    let by =
        |part: Part| panels.iter().enumerate().find_map(|(i, p)| Some((i, p.parts.iter().position(|x| *x == part)?)));
    let (panel, at) = by(Part::Clock).or_else(|| by(Part::Session)).unwrap_or((0, 0));
    if let Some(p) = panels.get_mut(panel).filter(|p| p.has_room()) {
        p.parts.insert(at, Part::Tray);
    }
}

/// After the launcher's button, or at the start.
pub(crate) fn add_workspaces(panels: &mut [Panel]) {
    if panels.iter().any(|p| p.parts.contains(&Part::Workspaces)) {
        return;
    }
    let after = |p: &Panel| p.parts.iter().position(|x| *x == Part::Launcher);
    let (panel, at) = panels.iter().enumerate().find_map(|(i, p)| Some((i, after(p)? + 1))).unwrap_or((0, 0));
    if let Some(p) = panels.get_mut(panel).filter(|p| p.has_room()) {
        p.parts.insert(at, Part::Workspaces);
    }
}

pub(crate) fn write(panels: &[Panel]) -> String {
    if panels.is_empty() {
        return "panels: []\n".into();
    }
    let line = |p: &Panel| {
        let parts: Vec<String> = p.parts.iter().map(write_part).collect();
        let length = if p.full { "full" } else { "fit" };
        let hides = if p.hides { "hides: true, " } else { "" };
        let monitor = match &p.monitor {
            On::Main => String::new(),
            On::All => "monitor: all, ".into(),
            On::Only(name) => format!("monitor: {}, ", quote(name)),
        };
        format!("  - {{edge: {}, {monitor}length: {length}, {hides}parts: [{}]}}\n", p.edge.name(), parts.join(", "))
    };
    "panels:\n".to_string() + &panels.iter().map(line).collect::<String>()
}
