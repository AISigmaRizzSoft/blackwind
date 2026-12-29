// SPDX-License-Identifier: MIT
//! Panels and their widgets in files.
use crate::settings::quote;
use interface::panels::{Edge, On, Panel, MAX_PANELS, MAX_WIDGETS};
use interface::widgets::{Kind, Widget};
use yaml_rust2::Yaml;

fn parse_widget(y: &Yaml) -> Option<Widget> {
    if let Some(id) = y["app"].as_str().filter(|id| !id.is_empty()) {
        return Some(Kind::App(id.into()).into());
    }
    // One that has to look in a certain way is `{clock: time}`.
    let (name, variant) = match y.as_hash().and_then(|h| h.front()) {
        Some((name, variant)) => (name.as_str()?, variant.as_str().unwrap_or_default()),
        None => (y.as_str()?, ""),
    };
    let (_, kind) = Kind::PLAIN.into_iter().find(|(n, _)| *n == name)?;
    Some(Widget::from(kind).with(variant))
}

/// None if this isn't a list. Skips what it doesn't know, so that versions can
/// share a file.
pub(crate) fn parse_widgets(y: &Yaml) -> Option<Vec<Widget>> {
    Some(y.as_vec()?.iter().filter_map(parse_widget).take(MAX_WIDGETS).collect())
}

pub(crate) fn write_widgets(widgets: &[Widget]) -> String {
    let one = |w: &Widget| match &w.kind {
        Kind::App(id) => format!("{{app: {}}}", quote(id)),
        plain => {
            let name = Kind::PLAIN.iter().find(|(_, k)| k == plain).map_or("", |(n, _)| n);
            w.variant_name().map_or(name.into(), |v| format!("{{{name}: {v}}}"))
        }
    };
    format!("[{}]", widgets.iter().map(one).collect::<Vec<_>>().join(", "))
}

/// None if this isn't a list. Skips what it doesn't know, so that versions can
/// share a file.
pub(crate) fn parse(y: &Yaml) -> Option<Vec<Panel>> {
    let panel = |y: &Yaml| {
        let edge = Edge::ALL.into_iter().find(|e| y["edge"].as_str() == Some(e.name()))?;
        Some(Panel {
            edge,
            monitor: On::named(y["monitor"].as_str().unwrap_or_default()),
            full: y["length"].as_str() != Some("fit"),
            hides: y["hides"].as_bool() == Some(true),
            widgets: parse_widgets(&y["parts"]).unwrap_or_default(),
        })
    };
    Some(y.as_vec()?.iter().filter_map(panel).take(MAX_PANELS).collect())
}

fn has(panels: &[Panel], kind: Kind) -> bool {
    panels.iter().any(|p| p.widgets.iter().any(|w| w.kind == kind))
}

/// Next to the clock, or where there is most likely room for it.
pub(crate) fn add_tray(panels: &mut [Panel]) {
    if has(panels, Kind::Tray) {
        return;
    }
    let by = |kind: Kind| {
        panels.iter().enumerate().find_map(|(i, p)| Some((i, p.widgets.iter().position(|w| w.kind == kind)?)))
    };
    let (panel, at) = by(Kind::Clock).or_else(|| by(Kind::Session)).unwrap_or((0, 0));
    if let Some(p) = panels.get_mut(panel).filter(|p| p.has_room()) {
        p.widgets.insert(at, Kind::Tray.into());
    }
}

/// After the launcher's button, or at the start.
pub(crate) fn add_workspaces(panels: &mut [Panel]) {
    if has(panels, Kind::Workspaces) {
        return;
    }
    let after = |p: &Panel| p.widgets.iter().position(|w| w.kind == Kind::Launcher);
    let (panel, at) = panels.iter().enumerate().find_map(|(i, p)| Some((i, after(p)? + 1))).unwrap_or((0, 0));
    if let Some(p) = panels.get_mut(panel).filter(|p| p.has_room()) {
        p.widgets.insert(at, Kind::Workspaces.into());
    }
}

/// In place of the session's menu. The quick settings have all of that.
pub(crate) fn add_hub(panels: &mut [Panel]) {
    if !has(panels, Kind::Hub) {
        if let Some(w) = panels.iter_mut().flat_map(|p| &mut p.widgets).find(|w| w.kind == Kind::Session) {
            *w = Kind::Hub.into();
        }
    }
}

pub(crate) fn write(panels: &[Panel]) -> String {
    if panels.is_empty() {
        return "panels: []\n".into();
    }
    let line = |p: &Panel| {
        let widgets = write_widgets(&p.widgets);
        let length = if p.full { "full" } else { "fit" };
        let hides = if p.hides { "hides: true, " } else { "" };
        let monitor = match &p.monitor {
            On::Main => String::new(),
            On::All => "monitor: all, ".into(),
            On::Only(name) => format!("monitor: {}, ", quote(name)),
        };
        format!("  - {{edge: {}, {monitor}length: {length}, {hides}parts: {widgets}}}\n", p.edge.name())
    };
    "panels:\n".to_string() + &panels.iter().map(line).collect::<String>()
}
