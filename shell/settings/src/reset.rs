// SPDX-License-Identifier: MIT
//! Takes the settings of one section back to what they were at first, after asking.
use bw_app::{Align, Id, Settings, Ui};
use bwbus::shortcuts::START;

/// Sections that have something to reset. The rest is things that the user has made or chosen, like a wallpaper.
pub const SECTIONS: [&str; 11] = [
    "accent",
    "app-list",
    "desktop",
    "lock",
    "lock-keys",
    "login",
    "other-apps",
    "shortcuts",
    "style",
    "typing",
    "windows",
];

/// The settings with those of this section as they were at first
pub fn without(section: &str, s: &Settings) -> Settings {
    let (mut s, first) = (s.clone(), Settings::default());
    match section {
        "accent" => s.accent = first.accent,
        "app-list" => s.xdg_apps = first.xdg_apps,
        "desktop" => s.desktop_icons = first.desktop_icons,
        "lock" => (s.lock_after, s.lock_asleep) = (first.lock_after, first.lock_asleep),
        "lock-keys" => {
            (s.caps_lock, s.num_lock, s.scroll_lock) = (first.caps_lock, first.num_lock, first.scroll_lock);
        }
        "login" => (s.reopen, s.terminal) = (first.reopen, first.terminal),
        "other-apps" => (s.front_ends, s.wine_driver) = (first.front_ends, first.wine_driver),
        // Those that start an app are the user's own.
        "shortcuts" => s.shortcuts.retain(|what, _| what.starts_with(START)),
        "style" => (s.dark, s.text_size) = (first.dark, first.text_size),
        "typing" => (s.kana, s.swap_escape) = (first.kana, first.swap_escape),
        "windows" => {
            (s.hover, s.hover_delay, s.hover_margin) = (first.hover, first.hover_delay, first.hover_margin);
            s.tiling = first.tiling;
        }
        _ => {}
    }
    s
}

/// The button for it, which is only there if something was changed
pub struct Reset {
    ask: Id,
    /// Holds what the user is asked.
    question: Id,
    no: Id,
    yes: Id,
}

impl Reset {
    /// Goes to the end of a row, such as one with a title.
    pub fn new(ui: &mut Ui, row: Id, title: &str) -> Reset {
        let question = ui.row(6.0);
        let text = ui.text("Reset all of these?");
        ui.set_class(text, "dim", true);
        ui.set_align(text, Align::Fill, Align::Center);
        let [ask, no, yes] = ["Reset", "Cancel", "Reset"].map(|n| {
            let button = ui.button(n);
            ui.set_class(button, "small", true);
            ui.set_align(button, Align::End, Align::Center);
            button
        });
        ui.set_class(yes, "main", true);
        ui.set_label(ask, &format!("Reset {title}"));
        for id in [text, no, yes] {
            ui.add(question, id);
        }
        ui.add(row, question);
        ui.add(row, ask);
        ui.set_class(row, "resets", true);
        for id in [question, ask] {
            ui.set_visible(id, false);
        }
        Reset { ask, question, no, yes }
    }

    pub fn show(&self, ui: &mut Ui, is_changed: bool) {
        let asks = is_changed && ui.is_visible(self.question);
        ui.set_visible(self.question, asks);
        ui.set_visible(self.ask, is_changed && !asks);
    }

    pub fn is_of(&self, id: Id) -> bool {
        [self.ask, self.no, self.yes].contains(&id)
    }

    /// None if it was something else, or else whether to do it.
    pub fn clicked(&self, ui: &mut Ui, id: Id) -> Option<bool> {
        if !self.is_of(id) {
            return None;
        }
        let asks = id == self.ask;
        ui.set_visible(self.question, asks);
        ui.set_visible(self.ask, id == self.no);
        match id {
            _ if asks => ui.focus(Some(self.no)),
            _ if id == self.no => ui.focus(Some(self.ask)),
            _ => {}
        }
        Some(id == self.yes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections() {
        let changed = Settings {
            dark: false,
            num_lock: true,
            wallpaper: "/x".into(),
            shortcuts: [("lock".to_string(), "Super+K".to_string()), (format!("{START}term"), "Super+T".into())].into(),
            ..Default::default()
        };
        for section in SECTIONS {
            assert!(crate::spec::UNITS.iter().any(|u| u.0 == section), "{section}");
            let is_same = without(section, &changed) == changed;
            assert_eq!(is_same, !["style", "lock-keys", "shortcuts"].contains(&section), "{section}");
        }
        let all = SECTIONS.iter().fold(changed.clone(), |s, section| without(section, &s));
        assert_eq!(all.shortcuts.len(), 1);
        assert_eq!(
            Settings { shortcuts: Default::default(), ..all },
            Settings { wallpaper: "/x".into(), ..Default::default() }
        );
    }
}
