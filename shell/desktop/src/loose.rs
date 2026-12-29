// SPDX-License-Identifier: MIT
//! Widgets on the desktop. Each one is a small window behind all the others, as large as it has to be.
use crate::panels::{Area, Spot};
use crate::widgets::{Host, Room, View};
use crate::{Desktop, Do, GAP};
use bw_app::panels::Edge;
use bw_app::widgets::Placed;
use bw_app::{Action, Level, Shell};
use std::io::Result;

/// On one monitor. The same widget can be on several.
pub struct Loose {
    pub window: u32,
    /// Its place in the settings
    pub which: usize,
    /// The number of the monitor
    pub monitor: usize,
    pub area: Area,
    /// It alone, or nothing if it can't be shown
    pub views: Vec<View>,
}

impl Desktop {
    /// Have them as the settings say.
    pub fn build_loose(&mut self) -> Result<()> {
        let all = self.s.settings().loose.clone();
        let ids: Vec<u32> = self.monitors.all().iter().map(|m| m.id).collect();
        let on = |(which, p): (usize, &Placed)| p.monitor.of(&ids).into_iter().map(move |m| (which, m));
        let wanted: Vec<(usize, usize)> = all.iter().enumerate().flat_map(on).collect();
        for gone in self.loose.drain(wanted.len().min(self.loose.len())..) {
            self.s.close(gone.window)?;
        }
        let editing = self.editor.is_some();
        for (i, (which, monitor)) in wanted.into_iter().enumerate() {
            if i == self.loose.len() {
                let window = self.s.open("Desktop widget", 1, 1)?;
                self.loose.push(Loose { window, which, monitor, area: Area::default(), views: vec![] });
            }
            let window = self.loose[i].window;
            let ui = self.s.ui(window);
            let root = ui.root();
            ui.clear(root);
            for (class, on) in [("loose", true), ("tiles", true), ("editing", editing)] {
                ui.set_class(root, class, on);
            }
            let view = self.view(window, root, which, all[which].widget.clone(), Room::Desktop);
            let l = &mut self.loose[i];
            (l.which, l.monitor, l.views) = (which, monitor, view.into_iter().collect());
        }
        Ok(())
    }

    /// After new backgrounds, which would be in front of them. [`Desktop::build_loose`] makes new ones.
    pub fn close_loose(&mut self) -> Result<()> {
        std::mem::take(&mut self.loose).iter().try_for_each(|l| self.s.close(l.window))
    }

    /// Where they can be on a monitor
    pub fn loose_room(&self, monitor: usize) -> Area {
        let Area { x, y, w, h } = self.work.get(monitor).copied().unwrap_or(self.screen);
        Area { x: x + GAP, y: y + GAP, w: (w - 2 * GAP).max(1), h: (h - 2 * GAP).max(1) }
    }

    /// Give each its size and place.
    pub fn arrange_loose(&mut self) -> Result<()> {
        for i in 0..self.loose.len() {
            let Loose { window, which, monitor, area: old, .. } = self.loose[i];
            let room = self.loose_room(monitor);
            let (_, (w, h)) = self.s.ui(window).wanted_size();
            let (w, h) = ((w as i32).clamp(1, room.w), (h as i32).clamp(1, room.h));
            let Some(placed) = self.s.settings().loose.get(which) else { continue };
            let (x, y) = placed.corner((room.w, room.h), (w, h));
            let area = Area { x: room.x + x, y: room.y + y, w, h };
            if area != old {
                self.s.resize(window, w as u32, h as u32)?;
                let Area { x, y, .. } = area;
                self.s.place(window, Shell { level: Level::Desktop, x, y, keyboard: false, hides: 0, held: false })?;
                self.loose[i].area = area;
            }
        }
        Ok(())
    }

    /// Where something opens that belongs to one: above it, or below if it is in the upper half.
    pub fn beside_loose(&self, i: usize, area: Area) -> Spot {
        let room = self.loose_room(self.loose[i].monitor);
        let edge = if area.y + area.h / 2 < room.y + room.h / 2 { Edge::Top } else { Edge::Bottom };
        Spot::Beside(edge, area)
    }

    pub fn loose_action(&mut self, i: usize, action: Action) -> Result<()> {
        if let Action::Menu(id) = action {
            if !self.loose[i].views.iter().any(|v| v.id == id) {
                let (window, area) = (self.loose[i].window, self.loose[i].area);
                let (x, y) = self.s.ui(window).pointer();
                let at = Area { x: area.x + x as i32, y: area.y + y as i32 - GAP, w: 0, h: 0 };
                let place = Host::Desktop(self.loose[i].which);
                return self.open_menu(Spot::Beside(Edge::Top, at), vec![("Edit widgets…", Do::Edit(place))]);
            }
        }
        self.widget_action(Host::Desktop(i), action)
    }
}
