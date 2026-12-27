// SPDX-License-Identifier: MIT
//! `bw-settings`: how BlackWind looks, and how to type in its windows.
mod monitors;
mod wallpaper;

use bw_app::settings::{ACCENTS, HOVER_DELAYS, HOVER_MARGINS, LOCK_AFTER, TEXT_SIZES};
use bw_app::{map, themes, Action, Align, App, Id, News, Press, Settings, SystemEvent, Ui};

const CSS: &str = "
.page { padding: 14px 20px 20px }
.page > .title, .section > .title { margin: 4px 2px 0 }
.page > .dim { margin: 0 2px }
.tabs { padding: 6px 12px; border-bottom: 1px solid alpha(@window_fg, 0.14) }
.tabs button { min-height: 34px; padding: 0 12px }
.tabs button.current { background: @accent; color: @accent_fg }
.footer { padding: 6px 12px }
.swatch { padding: 0; min-width: 26px; min-height: 26px; border-radius: 13px }
.swatch:checked { outline: 2px solid @window_fg }
.violet, .violet:hover, .violet:checked { background: #8b6cff }
.blue, .blue:hover, .blue:checked { background: #3b82f6 }
.green, .green:hover, .green:checked { background: #22a06b }
.orange, .orange:hover, .orange:checked { background: #e8710a }
.number { min-width: 4.2em }
.themes { padding: 9px 0 }
.themes button.chosen { background: @accent; color: @accent_fg }
.status { margin: 0 2px }
.map { padding: 14px 0 6px }
.help { padding: 0 0 10px }
.monitor { padding: 0; border-radius: 6px; outline: 1px solid alpha(@window_fg, 0.2) }
.monitor.chosen { outline: 2px solid @accent }
.monitor.off { opacity: 0.45 }
.place { min-width: 4px; border-radius: 2px; background: @accent }
.pictures { padding: 12px 0 }
.pictures.many { min-height: 169px }
.pictures button { padding: 0; min-width: 142px; min-height: 80px; border-radius: 8px }
.pictures button.chosen { outline: 3px solid @accent }
.pictures button .short { margin: 0 8px }
.new-row { min-height: 4px; border-radius: 2px; background: @accent }
.moves { padding: 9px 0 }
";

/// One with its value next to it.
struct Slider {
    row: Id,
    slider: Id,
    value: Id,
}

impl Slider {
    fn new(
        ui: &mut Ui,
        card: Id,
        (name, about): (&str, &str),
        range: std::ops::RangeInclusive<i64>,
        step: f64,
    ) -> Slider {
        let both = ui.row(4.0);
        let slider = ui.slider(*range.start() as f64, *range.end() as f64, step, *range.start() as f64);
        ui.set_label(slider, name);
        ui.set_align(slider, Align::Fill, Align::Center);
        let value = ui.text("");
        ui.set_class(value, "number", true);
        ui.set_align(value, Align::Fill, Align::Center);
        ui.add(both, slider);
        ui.add(both, value);
        Slider { row: line(ui, card, name, about, both), slider, value }
    }

    fn show(&self, ui: &mut Ui, value: i64, unit: &str) {
        ui.set_value(self.slider, value as f64);
        ui.set_text(self.value, &format!("{value} {unit}"));
    }
}

struct Window {
    close: Id,
    navigation: Vec<Id>,
    pages: Vec<Id>,
    monitors: monitors::Card,
    dark: Id,
    accents: Vec<Id>,
    size: Slider,
    kana: Id,
    swap_escape: Id,
    hover: Id,
    delay: Slider,
    margin: Slider,
    lock_after: Slider,
    lock_asleep: Id,
    tiling: Id,
    reopen: Id,
    terminal: Id,
    wallpaper: wallpaper::Card,
    /// Holds a button for each theme.
    list: Id,
    themes: Vec<(Id, String)>,
    name: Id,
    save: Id,
    front_ends: Id,
    reset: Id,
    /// Says what went wrong, or where something was saved.
    status: Id,
}

/// A line with a name, what it means, and something to change it with.
fn line(ui: &mut Ui, card: Id, name: &str, about: &str, control: Id) -> Id {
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
    row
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

const PAGE_NAMES: [&str; 5] = ["Display", "Input", "Windows", "Session", "Themes"];

fn page(ui: &mut Ui, scroll: Id, title: &str, visible: bool) -> Id {
    let page = ui.column(10.0);
    ui.set_class(page, "page", true);
    ui.set_visible(page, visible);
    let title = ui.text(title);
    ui.set_class(title, "title", true);
    ui.add(page, title);
    ui.add(scroll, page);
    page
}

fn select_page(ui: &mut Ui, w: &Window, selected: usize) {
    for (i, button) in w.navigation.iter().enumerate() {
        ui.set_class(*button, "current", i == selected);
    }
    for (i, page) in w.pages.iter().enumerate() {
        ui.set_visible(*page, i == selected);
    }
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

    let tabs = ui.row(4.0);
    ui.set_class(tabs, "tabs", true);
    ui.add(ui.root(), tabs);
    let mut navigation = vec![];
    for name in PAGE_NAMES {
        let button = ui.button(name);
        ui.set_align(button, Align::Center, Align::Center);
        ui.set_label(button, name);
        ui.set_class(button, "current", name == "Display");
        ui.add(tabs, button);
        navigation.push(button);
    }
    let scroll = ui.scroll();
    ui.set_expand(scroll, true, true);
    ui.add(ui.root(), scroll);

    let display = page(ui, scroll, "Display", true);
    let monitors = monitors::Card::new(ui, display);
    let look = card(ui, display, "Appearance");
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
    let size = Slider::new(ui, look, ("Text size", ""), TEXT_SIZES, 1.0);

    let input = page(ui, scroll, "Input", false);
    let typing = card(ui, input, "Typing");
    let kana = ui.switch(false);
    line(ui, typing, "Kana input", "Latin letters become kana. Space changes to katakana, Enter accepts.", kana);
    let try_it = ui.entry("", "Type something");
    line(ui, typing, "Try it", "", try_it);
    let swap_escape = ui.switch(false);
    line(ui, typing, "Swap Caps Lock and Escape", "In all apps", swap_escape);

    let window_page = page(ui, scroll, "Windows", false);
    let windows = card(ui, window_page, "Window behavior");
    let hover = ui.switch(false);
    line(ui, windows, "Select windows by hovering", "The window under the pointer gets the keyboard.", hover);
    let delay = Slider::new(ui, windows, ("Delay", "Before that happens"), HOVER_DELAYS, 50.0);
    let about = "At the edges of windows";
    let margin = Slider::new(ui, windows, ("Safe zone", about), HOVER_MARGINS, 2.0);
    let tiling = ui.switch(false);
    line(ui, windows, "Tile windows on new workspaces", "Super+Y changes it for the one you are on.", tiling);

    let lock = card(ui, window_page, "Lock screen");
    let about = "Without a key or the mouse. Not while something is full screen.";
    let lock_after = Slider::new(ui, lock, ("Lock by itself", about), LOCK_AFTER, 1.0);
    let lock_asleep = ui.switch(true);
    line(ui, lock, "Lock after sleep", "When the computer wakes up", lock_asleep);

    let session_page = page(ui, scroll, "Session", false);
    let session = card(ui, session_page, "Login");
    let reopen = ui.switch(true);
    line(ui, session, "Open apps again", "After logging in, where they were", reopen);
    let terminal = ui.entry("", "Any");
    ui.set_align(terminal, Align::Fill, Align::Center);
    line(ui, session, "Terminal", "The app in the launcher that Super+Enter starts", terminal);

    let wallpaper = wallpaper::Card::new(ui, display);

    let theme_page = page(ui, scroll, "Themes", false);
    let theme = card(ui, theme_page, "Theme");
    let list = ui.column(6.0);
    ui.set_class(list, "themes", true);
    ui.add(theme, list);
    let saving = ui.row(6.0);
    ui.set_align(saving, Align::Fill, Align::Center);
    let name = ui.entry("", "Name");
    let save = ui.button("Save");
    ui.add(saving, name);
    ui.add(saving, save);
    line(ui, theme, "Save the current look", "Colors, panels, wallpaper and style sheet", saving);
    ui.set_label(name, "Name of the theme");
    let front_ends = ui.switch(false);
    let about = "Experimental. Apps made with GTK 4 get this look the next time you open them.";
    line(ui, theme, "Theme other apps too", about, front_ends);

    let footer = ui.row(8.0);
    ui.set_class(footer, "footer", true);
    ui.set_align(footer, Align::Fill, Align::Center);
    let status = ui.paragraph("");
    ui.set_class(status, "status", true);
    ui.set_visible(status, false);
    ui.set_expand(status, true, false);
    ui.add(footer, status);
    let reset = ui.button("Reset to defaults");
    ui.set_align(reset, Align::End, Align::Center);
    ui.add(footer, reset);
    ui.add(ui.root(), footer);
    Window {
        close,
        navigation,
        pages: vec![display, input, window_page, session_page, theme_page],
        monitors,
        dark,
        accents,
        size,
        kana,
        swap_escape,
        hover,
        delay,
        margin,
        lock_after,
        lock_asleep,
        tiling,
        reopen,
        terminal,
        wallpaper,
        list,
        themes: vec![],
        name,
        save,
        front_ends,
        reset,
        status,
    }
}

/// Show the themes there are, in rows.
fn list_themes(ui: &mut Ui, w: &mut Window) {
    ui.clear(w.list);
    w.themes.clear();
    for names in themes::list().chunks(3) {
        let row = ui.row(6.0);
        for name in names {
            let button = ui.empty_button(Press::Click);
            let label = ui.short_text(name);
            ui.add(button, label);
            ui.add(row, button);
            w.themes.push((button, name.clone()));
        }
        ui.add(w.list, row);
    }
}

/// Make the controls match the settings.
fn show(ui: &mut Ui, w: &Window, s: &Settings) {
    ui.set_on(w.dark, s.dark);
    ui.set_on(w.kana, s.kana);
    ui.set_on(w.front_ends, s.front_ends);
    w.size.show(ui, s.text_size, "px");
    ui.set_on(w.swap_escape, s.swap_escape);
    ui.set_on(w.hover, s.hover);
    w.delay.show(ui, s.hover_delay, "ms");
    w.margin.show(ui, s.hover_margin, "px");
    w.lock_after.show(ui, s.lock_after, "min");
    if s.lock_after == 0 {
        ui.set_text(w.lock_after.value, "never");
    }
    ui.set_on(w.lock_asleep, s.lock_asleep);
    ui.set_on(w.tiling, s.tiling);
    ui.set_on(w.reopen, s.reopen);
    // Not while the user types in it.
    if ui.text_of(w.terminal) != s.terminal {
        ui.set_text(w.terminal, &s.terminal);
    }
    for slider in [&w.delay, &w.margin] {
        ui.set_visible(slider.row, s.hover);
    }
    for (button, name) in &w.themes {
        ui.set_class(*button, "chosen", *name == s.theme);
    }
    if let Some(i) = ACCENTS.iter().position(|(n, _)| *n == s.accent) {
        ui.set_on(w.accents[i], true);
    }
}

fn main() -> std::io::Result<()> {
    bwbus::until_session_ends(run())
}

fn run() -> std::io::Result<()> {
    let mut app = App::new("Settings", CSS, 520, 440)?;
    let mut w = build(app.ui());
    list_themes(app.ui(), &mut w);
    let settings = app.session.settings().clone();
    show(app.ui(), &w, &settings);
    w.monitors.refresh(&mut app);
    w.wallpaper.show(app.ui(), &settings.wallpaper);
    app.session.find_pictures()?;
    loop {
        let mut picture = None;
        let action = match app.next_news()? {
            News::Action(_, a) => a,
            News::Pictures(all) => {
                w.wallpaper.list(&mut app, all)?;
                continue;
            }
            News::Picture { path, image, .. } => {
                // One from the entry is used once we know that it can be read.
                let Some(result) = w.wallpaper.arrived(app.ui(), path, image) else { continue };
                picture = Some(result);
                Action::Clicked(app.ui().root())
            }
            News::Close(_) => break,
            // The last one when there are other monitors.
            News::System(SystemEvent::Screen { .. }) => {
                w.monitors.refresh(&mut app);
                continue;
            }
            _ => continue,
        };
        // Other programs may have changed something since.
        let old = Settings::load();
        let mut s = old.clone();
        let mut status = None;
        if let Some(result) = w.monitors.action(&mut app, &action) {
            app.ui().set_visible(w.status, result.is_err());
            if let Err(why) = result {
                app.ui().set_text(w.status, &why);
                app.reveal(w.status);
            }
            continue;
        }
        if picture.is_none() {
            picture = w.wallpaper.action(&mut app, &action)?;
        }
        match action {
            _ if picture.is_some() => match picture.unwrap() {
                Ok(path) => s.wallpaper = path,
                Err(why) => status = Some(why),
            },
            Action::Clicked(id) if w.navigation.contains(&id) => {
                let selected = w.navigation.iter().position(|button| *button == id).unwrap();
                select_page(app.ui(), &w, selected);
                continue;
            }
            Action::Clicked(id) if id == w.close => break,
            Action::Clicked(id) if id == w.reset => {
                let Settings { desktop, wallpaper, panels, .. } = s;
                s = Settings { desktop, wallpaper, panels, ..Default::default() }
            }
            Action::Toggled(id, on) if id == w.dark => s.dark = on,
            Action::Toggled(id, on) if id == w.kana => s.kana = on,
            Action::Toggled(id, on) if id == w.swap_escape => s.swap_escape = on,
            Action::Toggled(id, on) if id == w.hover => s.hover = on,
            Action::Toggled(id, on) if id == w.lock_asleep => s.lock_asleep = on,
            Action::Toggled(id, on) if id == w.tiling => s.tiling = on,
            Action::Toggled(id, on) if id == w.reopen => s.reopen = on,
            Action::Toggled(id, on) if id == w.front_ends => s.front_ends = on,
            Action::Toggled(id, _) => {
                if let Some(i) = w.accents.iter().position(|a| *a == id) {
                    s.accent = ACCENTS[i].0.into();
                }
            }
            Action::Clicked(id) if id == w.save => {
                let name = app.ui().text_of(w.name).trim().to_string();
                match themes::save(&name, &old) {
                    Ok(_) => {
                        status = Some(format!(
                            "Saved. To share it, hand on the folder blackwind/themes/{name} in your configuration folder."
                        ));
                        s.theme = name;
                        app.ui().set_text(w.name, "");
                        list_themes(app.ui(), &mut w);
                    }
                    Err(e) => status = Some(format!("Can't save the theme: {e}")),
                }
            }
            Action::Clicked(id) => {
                let Some((_, name)) = w.themes.iter().find(|t| t.0 == id) else { continue };
                match themes::apply(name, &old) {
                    Ok(new) => s = new,
                    Err(e) => status = Some(format!("Can't use {name}: {e}")),
                }
            }
            Action::Changed(id) if id == w.terminal => s.terminal = app.ui().text_of(id).to_string(),
            Action::Changed(id) => {
                let value = app.ui().value(id) as i64;
                match id {
                    _ if id == w.size.slider => s.text_size = value,
                    _ if id == w.delay.slider => s.hover_delay = value,
                    _ if id == w.margin.slider => s.hover_margin = value,
                    _ if id == w.lock_after.slider => s.lock_after = value,
                    _ => {}
                }
            }
            _ => {}
        }
        if s != old {
            match s.save() {
                // There may be no shell to tell.
                Ok(()) => drop(app.session.call("shell", "settings-changed", map([]))),
                Err(e) => status = Some(format!("Can't save the settings: {e}")),
            }
            show(app.ui(), &w, &s);
            w.wallpaper.show(app.ui(), &s.wallpaper);
            app.session.apply(s)?;
        }
        app.ui().set_visible(w.status, status.is_some());
        if let Some(status) = status {
            app.ui().set_text(w.status, &status);
            app.reveal(w.status);
        }
    }
    Ok(())
}
