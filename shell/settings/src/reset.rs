// SPDX-License-Identifier: MIT
//! Takes settings back to what they were at first.
use crate::search;
use bw_app::symbols::Symbol;
use bw_app::{Align, Id, Press, Settings, Ui};
use bwbus::shortcuts::START;

/// The settings with this one as it was at first
pub fn without(setting: &str, s: &Settings) -> Settings {
    let (mut s, first) = (s.clone(), Settings::default());
    match setting {
        "accent" => s.accent = first.accent,
        "dark" => s.dark = first.dark,
        "desktop-icons" => s.desktop_icons = first.desktop_icons,
        "front-ends" => s.front_ends = first.front_ends,
        "hover" => s.hover = first.hover,
        "hover-delay" => s.hover_delay = first.hover_delay,
        "hover-margin" => s.hover_margin = first.hover_margin,
        "kana" => s.kana = first.kana,
        "lock-after" => s.lock_after = first.lock_after,
        "lock-asleep" => s.lock_asleep = first.lock_asleep,
        // These are next to each other, with one button.
        "lock-keys" => (s.caps_lock, s.num_lock, s.scroll_lock) = (first.caps_lock, first.num_lock, first.scroll_lock),
        "reopen" => s.reopen = first.reopen,
        // Those that start an app are the user's own.
        "shortcuts" => s.shortcuts.retain(|what, _| what.starts_with(START)),
        "swap-escape" => s.swap_escape = first.swap_escape,
        "terminal" => s.terminal = first.terminal,
        "text-size" => s.text_size = first.text_size,
        "tiling" => s.tiling = first.tiling,
        "wine-driver" => s.wine_driver = first.wine_driver,
        "xdg-apps" => s.xdg_apps = first.xdg_apps,
        _ => unreachable!("{setting} can't be reset"),
    }
    s
}

/// The button that resets one setting, which is only there if that was changed. Where there is little room, it is only
/// a symbol.
pub struct Undo {
    pub button: Id,
    /// The line that it is in
    pub row: Id,
    word: Id,
    symbol: Id,
}

impl Undo {
    /// Goes to the end of a row.
    pub fn new(ui: &mut Ui, row: Id, name: &str) -> Undo {
        let button = ui.empty_button(Press::Click);
        ui.set_class(button, "small", true);
        ui.set_label(button, &format!("Reset {name}"));
        ui.set_align(button, Align::End, Align::Center);
        let word = ui.text("Reset");
        let symbol = Symbol::Restart.show(ui, 14.0);
        for part in [word, symbol] {
            ui.set_align(part, Align::Center, Align::Center);
            ui.add(button, part);
        }
        ui.set_visible(symbol, false);
        ui.set_visible(button, false);
        ui.add(row, button);
        Undo { button, row, word, symbol }
    }

    /// Goes before the control in a line.
    pub fn in_line(ui: &mut Ui, row: Id) -> Undo {
        let undo = Undo::new(ui, row, &search::name_of(row));
        let last = ui.children(row).len() - 1;
        ui.move_to(undo.button, last - 1);
        undo
    }

    pub fn show(&self, ui: &mut Ui, is_changed: bool) {
        ui.set_visible(self.button, is_changed);
    }

    pub fn set_narrow(&self, ui: &mut Ui, is_narrow: bool) {
        ui.set_visible(self.word, !is_narrow);
        ui.set_visible(self.symbol, is_narrow);
    }
}

/// The button that resets many at once after asking, which is only there if something was changed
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
    fn one_at_a_time() {
        let changed = Settings {
            dark: false,
            num_lock: true,
            wallpaper: "/x".into(),
            shortcuts: [("lock".to_string(), "Super+K".to_string()), (format!("{START}term"), "Super+T".into())].into(),
            ..Default::default()
        };
        assert_eq!(without("dark", &changed), Settings { dark: true, ..changed.clone() });
        assert_eq!(without("lock-keys", &changed), Settings { num_lock: false, ..changed.clone() });
        assert!(without("hover", &changed) == changed);
        assert!(without("shortcuts", &changed).shortcuts.keys().eq([&format!("{START}term")]));
    }
}
