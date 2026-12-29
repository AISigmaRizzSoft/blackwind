// SPDX-License-Identifier: MIT
//! Panels and their widgets in files.
use crate::settings::quote;
use interface::panels::{Edge, On, Panel, MAX_PANELS, MAX_WIDGETS};
use interface::widgets::{Kind, Placed, Widget, WHOLE};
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
pub(crate) fn parse_widgets(y: &Yaml, fits: fn(&Kind) -> bool) -> Option<Vec<Widget>> {
    let all = y.as_vec()?.iter().filter_map(parse_widget);
    Some(all.filter(|w| fits(&w.kind)).take(MAX_WIDGETS).collect())
}

pub(crate) fn write_widgets(widgets: &[Widget]) -> String {
    format!("[{}]", widgets.iter().map(write_widget).collect::<Vec<_>>().join(", "))
}

fn write_widget(w: &Widget) -> String {
    match &w.kind {
        Kind::App(id) => format!("{{app: {}}}", quote(id)),
        plain => {
            let name = Kind::PLAIN.iter().find(|(_, k)| k == plain).map_or("", |(n, _)| n);
            w.variant_name().map_or(name.into(), |v| format!("{{{name}: {v}}}"))
        }
    }
}

/// None if this isn't a list. Skips what it doesn't know.
pub(crate) fn parse_placed(y: &Yaml) -> Option<Vec<Placed>> {
    let one = |y: &Yaml| {
        let at = |i: usize| y["at"][i].as_i64().map(|at| at.clamp(0, WHOLE as i64) as i32);
        let monitor = On::named(y["monitor"].as_str().unwrap_or_default());
        Some(Placed { widget: parse_widget(&y["widget"])?, monitor, at: (at(0)?, at(1)?) })
    };
    Some(y.as_vec()?.iter().filter_map(one).take(MAX_WIDGETS).collect())
}

pub(crate) fn write_placed(all: &[Placed]) -> String {
    let one = |p: &Placed| {
        let (widget, (x, y)) = (write_widget(&p.widget), p.at);
        format!("{{widget: {widget}, at: [{x}, {y}]{}}}", write_monitor(&p.monitor, ", ", ""))
    };
    format!("[{}]", all.iter().map(one).collect::<Vec<_>>().join(", "))
}

/// Nothing for the main one, which it is without this
fn write_monitor(on: &On, before: &str, after: &str) -> String {
    match on {
        On::Main => String::new(),
        On::All => format!("{before}monitor: all{after}"),
        On::Only(name) => format!("{before}monitor: {}{after}", quote(name)),
    }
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
            widgets: parse_widgets(&y["parts"], Kind::fits_panel).unwrap_or_default(),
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
        let monitor = write_monitor(&p.monitor, "", ", ");
        format!("  - {{edge: {}, {monitor}length: {length}, {hides}parts: {widgets}}}\n", p.edge.name())
    };
    "panels:\n".to_string() + &panels.iter().map(line).collect::<String>()
}
