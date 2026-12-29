// SPDX-License-Identifier: MIT
//! The quick settings: a window by the panel, made of widgets. Small ones are three across, and others have a row each.
use crate::panels::{Area, Spot};
use crate::widgets::{Host, Room, View};
use crate::{Desktop, Do, GAP};
use bw_app::widgets::Kind;
use bw_app::{Action, Align, Id, Level, Shell};
use std::io::{ErrorKind, Result};

/// As the style sheet has it: three small ones, and what is around them.
const WIDTH: i32 = 354;
const SPACING: f32 = 8.0;

pub struct Hub {
    pub window: u32,
    /// The number of its monitor
    pub monitor: usize,
    pub area: Area,
    spot: Spot,
    /// Holds the widgets.
    pub bar: Id,
    pub views: Vec<View>,
}

impl Desktop {
    /// By its button, or by the first one there is.
    pub fn open_hub(&mut self, by: Option<Spot>) -> Result<()> {
        self.close_launcher()?;
        self.close_menu()?;
        if self.hub.is_some() {
            return Ok(());
        }
        let button = (0..self.panels.len()).find_map(|i| {
            let host = Host::Panel(i);
            Some((host, self.views(host).iter().find(|v| v.widget.kind == Kind::Hub)?.id))
        });
        let spot = by.or_else(|| button.map(|(host, id)| self.beside(host, id)));
        let room = self.clear[0];
        let spot = spot.unwrap_or(Spot::Above(room.right(), room.bottom()));
        let (Spot::Above(x, y) | Spot::Beside(_, Area { x, y, .. })) = spot;
        let monitor = self.monitors.at(x, y);
        let window = self.s.open("Quick settings", WIDTH as u32, 1)?;
        let bar = self.s.ui(window).root();
        self.hub = Some(Hub { window, monitor, area: Area::default(), spot, bar, views: vec![] });
        self.build_hub()
    }

    pub fn close_hub(&mut self) -> Result<()> {
        self.hub.take().map_or(Ok(()), |h| self.s.close(h.window))
    }

    /// Fill it as the settings say, if it is open.
    pub fn build_hub(&mut self) -> Result<()> {
        let Some(window) = self.hub.as_ref().map(|h| h.window) else { return Ok(()) };
        let editing = self.editor.is_some();
        let widgets = self.s.settings().hub.clone();
        let ui = self.s.ui(window);
        let root = ui.root();
        ui.clear(root);
        for (class, on) in [("hub", true), ("tiles", true), ("editing", editing), ("selected", false)] {
            ui.set_class(root, class, on);
        }
        let scroll = ui.scroll();
        ui.set_expand(scroll, true, true);
        let bar = ui.flow(SPACING);
        ui.set_expand(bar, true, false);
        if widgets.is_empty() {
            let empty = ui.text(if editing { "Drag something here" } else { "Nothing is here yet" });
            ui.set_class(empty, "dim", true);
            ui.set_class(empty, "empty", true);
            ui.set_align(empty, Align::Center, Align::Center);
            ui.add(bar, empty);
        }
        ui.add(scroll, bar);
        ui.add(root, scroll);
        let all = widgets.into_iter().enumerate();
        let views = all.filter_map(|(at, widget)| self.view(window, bar, at, widget, Room::Hub)).collect();
        if let Some(h) = &mut self.hub {
            (h.bar, h.views) = (bar, views);
        }
        self.read_sound();
        self.show_time();
        // This gives it its size, too.
        self.show_tasks()?;
        self.show_tray()
    }

    /// Give it the height that it needs.
    pub fn arrange_hub(&mut self) -> Result<()> {
        self.show_states();
        let Some(Hub { window, area: old, spot, .. }) = self.hub else { return Ok(()) };
        let room = self.clear_at(spot);
        let height = self.s.ui(window).height_for(WIDTH as f32).ceil() as i32;
        let (w, h) = (WIDTH.min(room.w), height.min(room.h - 2 * GAP).max(1));
        let (x, y) = self.corner(spot, (w, h));
        let area = Area { x, y, w, h };
        if area != old {
            self.s.resize(window, w as u32, h as u32)?;
            self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })?;
        }
        if let Some(h) = &mut self.hub {
            h.area = area;
        }
        Ok(())
    }

    pub fn hub_action(&mut self, action: Action) -> Result<()> {
        let Some(h) = &self.hub else { return Ok(()) };
        let (window, area) = (h.window, h.area);
        if let Action::Menu(id) = action {
            if !h.views.iter().any(|v| v.id == id) {
                let (x, y) = self.s.ui(window).pointer();
                let at = Spot::Above(area.x + x as i32, area.y + y as i32);
                return self.open_menu(at, vec![("Edit quick settings…", Do::Edit(Host::Hub))]);
            }
        }
        self.widget_action(Host::Hub, action)
    }

    /// Have the compositor do what the keys for a tool do.
    pub fn ask_tool(&mut self, name: &str) -> Result<()> {
        let body = crate::map([("name", name.into())]);
        match self.s.call("compositor", "ask-tool", body) {
            Err(e) if e.kind() == ErrorKind::Other => self.notify("This doesn't work now", &format!("{e}."), 8),
            r => r.map(drop),
        }
    }
}
