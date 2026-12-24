// SPDX-License-Identifier: MIT
//! `bw-settings`: how BlackWind's own windows look, and how to type in them.
use bw_app::settings::{ACCENTS, TEXT_SIZES};
use bw_app::{map, Action, Align, App, Id, Press, Settings, Ui};

const CSS: &str = "
.page { padding: 14px 20px 20px }
.page > .title { margin: 4px 2px 0 }
.page > .dim { margin: 0 2px }
.swatch { padding: 0; min-width: 26px; min-height: 26px; border-radius: 13px }
.swatch:checked { outline: 2px solid @window_fg }
.violet, .violet:hover, .violet:checked { background: #8b6cff }
.blue, .blue:hover, .blue:checked { background: #3b82f6 }
.green, .green:hover, .green:checked { background: #22a06b }
.orange, .orange:hover, .orange:checked { background: #e8710a }
.number { min-width: 3em }
";

struct Window {
    close: Id,
    dark: Id,
    accents: Vec<Id>,
    size: Id,
    size_text: Id,
    kana: Id,
    reset: Id,
    /// Says if something went wrong.
    status: Id,
}

/// A line with a name, what it means, and something to change it with.
fn line(ui: &mut Ui, card: Id, name: &str, about: &str, control: Id) {
    let row = ui.row(16.0);
    let texts = ui.column(1.0);
    let title = ui.text(name);
    ui.add(texts, title);
    if !about.is_empty() {
        let about = ui.paragraph(about);
        ui.set_class(about, "dim", true);
        ui.add(texts, about);
    }
    ui.set_expand(texts, true, false);
    ui.set_align(texts, Align::Fill, Align::Center);
    ui.set_label(control, name);
    ui.add(row, texts);
    ui.add(row, control);
    ui.add(card, row);
}

fn card(ui: &mut Ui, page: Id, title: &str) -> Id {
    let title = ui.text(title);
    ui.set_class(title, "title", true);
    ui.add(page, title);
    let card = ui.column(0.0);
    ui.set_class(card, "card", true);
    ui.add(page, card);
    card
}

fn build(ui: &mut Ui) -> Window {
    let header = ui.row(8.0);
    ui.set_class(header, "headerbar", true);
    let title = ui.text("Settings");
    ui.set_expand(title, true, false);
    ui.set_align(title, Align::Fill, Align::Center);
    let close = ui.button("✕");
    ui.set_class(close, "flat", true);
    ui.set_label(close, "Close");
    ui.add(header, title);
    ui.add(header, close);
    ui.add(ui.root(), header);

    let scroll = ui.scroll();
    ui.set_expand(scroll, false, true);
    ui.add(ui.root(), scroll);
    let page = ui.column(10.0);
    ui.set_class(page, "page", true);
    ui.add(scroll, page);

    let look = card(ui, page, "Appearance");
    let dark = ui.switch(true);
    line(ui, look, "Dark style", "", dark);
    let swatches = ui.row(9.0);
    ui.set_align(swatches, Align::End, Align::Center);
    let mut accents = vec![];
    for (name, _) in ACCENTS {
        let b = ui.empty_button(Press::Radio);
        ui.set_class(b, "swatch", true);
        ui.set_class(b, name, true);
        ui.set_label(b, name);
        ui.add(swatches, b);
        accents.push(b);
    }
    line(ui, look, "Accent color", "", swatches);
    let sizing = ui.row(4.0);
    let size = ui.slider(*TEXT_SIZES.start() as f64, *TEXT_SIZES.end() as f64, 1.0, 15.0);
    ui.set_label(size, "Text size");
    ui.set_align(size, Align::Fill, Align::Center);
    let size_text = ui.text("");
    ui.set_class(size_text, "number", true);
    ui.set_align(size_text, Align::Fill, Align::Center);
    ui.add(sizing, size);
    ui.add(sizing, size_text);
    line(ui, look, "Text size", "", sizing);

    let typing = card(ui, page, "Typing");
    let kana = ui.switch(false);
    line(ui, typing, "Kana input", "Latin letters become kana. Space changes to katakana, Enter accepts.", kana);
    let try_it = ui.entry("", "Type something");
    line(ui, typing, "Try it", "", try_it);

    let status = ui.paragraph("");
    ui.set_visible(status, false);
    ui.add(page, status);
    let reset = ui.button("Reset to defaults");
    ui.set_align(reset, Align::End, Align::Fill);
    ui.add(page, reset);
    Window { close, dark, accents, size, size_text, kana, reset, status }
}

/// Make the controls match the settings.
fn show(ui: &mut Ui, w: &Window, s: &Settings) {
    ui.set_on(w.dark, s.dark);
    ui.set_on(w.kana, s.kana);
    ui.set_value(w.size, s.text_size as f64);
    ui.set_text(w.size_text, &format!("{} px", s.text_size));
    if let Some(i) = ACCENTS.iter().position(|(n, _)| *n == s.accent) {
        ui.set_on(w.accents[i], true);
    }
}

fn main() -> std::io::Result<()> {
    bwbus::until_session_ends(run())
}

fn run() -> std::io::Result<()> {
    let mut app = App::new("Settings", CSS, 520, 440)?;
    let w = build(app.ui());
    let settings = app.session.settings().clone();
    show(app.ui(), &w, &settings);
    while let Some(action) = app.next_action()? {
        // Other programs may have changed something since.
        let old = Settings::load();
        let mut s = old.clone();
        match action {
            Action::Clicked(id) if id == w.close => break,
            Action::Clicked(id) if id == w.reset => {
                s = Settings { desktop: s.desktop, wallpaper: s.wallpaper, ..Default::default() }
            }
            Action::Toggled(id, on) if id == w.dark => s.dark = on,
            Action::Toggled(id, on) if id == w.kana => s.kana = on,
            Action::Toggled(id, _) => {
                if let Some(i) = w.accents.iter().position(|a| *a == id) {
                    s.accent = ACCENTS[i].0.into();
                }
            }
            Action::Changed(id) if id == w.size => s.text_size = app.ui().value(id) as i64,
            _ => {}
        }
        if s != old {
            let saved = s.save();
            app.ui().set_visible(w.status, saved.is_err());
            match saved {
                // There may be no shell to tell.
                Ok(()) => drop(app.session.call("shell", "settings-changed", map([]))),
                Err(e) => app.ui().set_text(w.status, &format!("Can't save the settings: {e}")),
            }
            show(app.ui(), &w, &s);
            app.session.apply(s)?;
        }
    }
    Ok(())
}
