// SPDX-License-Identifier: MIT
//! The widget tree as assistive technology sees it, in AccessKit's terms.
use crate::colors::Hsv;
use crate::css::States;
use crate::input::{Action, Event};
use crate::tree::{Id, Kind, Press, Ui};
use accesskit::{ActionData, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
use std::fmt::Write;

fn node_id(id: Id) -> NodeId {
    NodeId((id.age as u64) << 32 | id.index as u64)
}

impl Ui {
    /// The name read out for a widget.
    fn spoken_name(&self, id: Id) -> String {
        let n = self.node(id);
        if let Some(l) = &n.label {
            return l.clone();
        }
        if let Kind::Label { text, .. } = &n.kind {
            return text.clone();
        }
        let shown = n.children.iter().filter(|c| self.node(**c).visible);
        let parts: Vec<String> = shown.map(|c| self.spoken_name(*c)).filter(|s| !s.is_empty()).collect();
        parts.join(" ")
    }

    /// The whole window for a screen reader, up to date after [`Ui::layout`].
    pub fn accessibility(&self) -> TreeUpdate {
        let mut nodes = vec![];
        let mut todo = vec![self.root()];
        while let Some(id) = todo.pop() {
            let n = self.node(id);
            let mut out = Node::new(match &n.kind {
                _ if id == self.root() => Role::Window,
                Kind::Box { .. } | Kind::Flow { .. } => Role::GenericContainer,
                Kind::Label { .. } => Role::Label,
                Kind::Image { .. } => Role::Image,
                Kind::Button { press: Press::Radio, .. } => Role::RadioButton,
                Kind::Button { .. } => Role::Button,
                Kind::Switch { .. } => Role::Switch,
                Kind::Slider { .. } => Role::Slider,
                Kind::Colors { .. } => Role::ColorWell,
                Kind::Entry(_) => Role::TextInput,
                Kind::Scroll { .. } => Role::ScrollView,
            });
            let r = n.rect;
            let (x, y) = (r.x as f64, r.y as f64);
            out.set_bounds(accesskit::Rect { x0: x, y0: y, x1: x + r.w as f64, y1: y + r.h as f64 });
            if !n.enabled() {
                out.set_disabled();
            }
            let usable = self.can_use(id);
            let toggled = |on: bool| if on { Toggled::True } else { Toggled::False };
            // What a button contains is its name.
            let mut contains = true;
            match &n.kind {
                Kind::Label { text, .. } => out.set_value(text.as_str()),
                Kind::Button { press, on } => {
                    out.set_label(self.spoken_name(id));
                    if *press != Press::Click {
                        out.set_toggled(toggled(*on));
                    }
                    contains = false;
                }
                Kind::Switch { on } => {
                    out.set_label(self.spoken_name(id));
                    out.set_toggled(toggled(*on));
                }
                Kind::Slider { min, max, step, value } => {
                    out.set_label(self.spoken_name(id));
                    out.set_min_numeric_value(*min);
                    out.set_max_numeric_value(*max);
                    out.set_numeric_value_step(*step);
                    out.set_numeric_value(*value);
                }
                Kind::Colors { hsv, .. } => {
                    out.set_label(self.spoken_name(id));
                    out.set_value(format!("#{:06x}", hsv.color() & 0xff_ffff));
                }
                Kind::Entry(f) => {
                    out.set_label(self.spoken_name(id));
                    out.set_value(f.text.as_str());
                    if !f.placeholder.is_empty() {
                        out.set_placeholder(f.placeholder.as_str());
                    }
                }
                Kind::Box { .. } | Kind::Flow { .. } | Kind::Scroll { .. } | Kind::Image { .. } => {
                    if let Some(l) = &n.label {
                        out.set_label(l.as_str());
                    }
                }
            }
            if usable {
                use accesskit::Action::*;
                let actions: &[accesskit::Action] = match &n.kind {
                    Kind::Button { .. } | Kind::Switch { .. } => &[Focus, Click],
                    Kind::Slider { .. } => &[Focus, Increment, Decrement, SetValue],
                    Kind::Entry(_) | Kind::Colors { .. } => &[Focus, SetValue],
                    _ => &[],
                };
                actions.iter().for_each(|a| out.add_action(*a));
            }
            if contains {
                let shown: Vec<Id> = n.children.iter().copied().filter(|c| self.node(*c).visible).collect();
                out.set_children(shown.iter().map(|c| node_id(*c)).collect::<Vec<_>>());
                todo.extend(shown.iter().rev());
            }
            nodes.push((node_id(id), out));
        }
        let mut info = TreeInfo::new(node_id(self.root()));
        info.toolkit_name = Some("libknight".into());
        let focus = node_id(self.focus.unwrap_or(self.root()));
        TreeUpdate { nodes, tree: Some(info), tree_id: TreeId::ROOT, focus }
    }

    /// Do what assistive technology asks. Returns whether that was possible.
    pub fn accessibility_action(&mut self, r: &ActionRequest) -> bool {
        let id = Id { index: r.target_node.0 as u32, age: (r.target_node.0 >> 32) as u32 };
        // It may ask about a widget that was just removed.
        if !self.exists(id) || !self.can_use(id) {
            return false;
        }
        use accesskit::Action as A;
        match (&self.node(id).kind, r.action, &r.data) {
            (Kind::Button { .. } | Kind::Switch { .. }, A::Click, _) => self.activate(id),
            (
                Kind::Button { .. } | Kind::Switch { .. } | Kind::Slider { .. } | Kind::Colors { .. } | Kind::Entry(_),
                A::Focus,
                _,
            ) => {
                self.show_focus = true;
                self.focus(Some(id));
            }
            (Kind::Slider { step, value, .. }, A::Increment, _) => self.slide(id, value + step),
            (Kind::Slider { step, value, .. }, A::Decrement, _) => self.slide(id, value - step),
            (Kind::Slider { .. }, A::SetValue, Some(ActionData::NumericValue(v))) => self.slide(id, *v),
            (Kind::Colors { hsv, .. }, A::SetValue, Some(ActionData::Value(v))) => {
                let digits = v.trim().trim_start_matches('#');
                let Some(color) = u32::from_str_radix(digits, 16).ok().filter(|_| digits.len() == 6) else {
                    return false;
                };
                self.pick(id, Hsv::of(color, *hsv));
            }
            (Kind::Entry(f), A::SetValue, Some(ActionData::Value(v))) => {
                let end = f.text.len();
                self.focus(Some(id));
                self.move_cursor(id, 0, false);
                self.move_cursor(id, end, true);
                if v.is_empty() {
                    self.set_text(id, "");
                    self.actions.push(Action::Changed(id));
                } else {
                    self.event(Event::Text(v.to_string()));
                }
            }
            _ => return false,
        }
        true
    }

    /// The tree with names, styles classes and positions, for debugging.
    pub fn dump(&self) -> String {
        let (mut out, mut todo) = (String::new(), vec![(self.root(), 0)]);
        while let Some((id, depth)) = todo.pop() {
            let (n, r) = (self.node(id), self.node(id).rect);
            let _ = write!(out, "{:1$}{2}", "", depth * 2, n.name);
            if !n.css_id.is_empty() {
                let _ = write!(out, "#{}", n.css_id);
            }
            n.classes.iter().for_each(|c| out.extend([".", c]));
            let _ = write!(out, " {}x{}+{}+{}", r.w, r.h, r.x, r.y);
            for (state, name) in
                [(States::FOCUS, "focus"), (States::CHECKED, "checked"), (States::DISABLED, "disabled")]
            {
                if n.states.has(state) {
                    let _ = write!(out, " {name}");
                }
            }
            if !n.visible {
                out += " hidden";
            }
            let text = self.text_of(id);
            let _ = if text.is_empty() { writeln!(out) } else { writeln!(out, " {text:?}") };
            todo.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
        }
        out
    }
}

/// A line for each widget, about as a screen reader would say it.
pub fn describe(update: &TreeUpdate) -> String {
    let mut out = String::new();
    for (id, n) in &update.nodes {
        if n.role() == Role::GenericContainer {
            continue;
        }
        let _ = write!(out, "{:?}", n.role());
        for text in [n.label(), n.value()].into_iter().flatten() {
            let _ = write!(out, " {text:?}");
        }
        if let Some(v) = n.numeric_value() {
            let _ = write!(out, " {v}");
        }
        match n.toggled() {
            Some(Toggled::True) => out += " on",
            Some(_) => out += " off",
            None => {}
        }
        if n.is_disabled() {
            out += " disabled";
        }
        if *id == update.focus {
            out += " focused";
        }
        out += "\n";
    }
    out
}
