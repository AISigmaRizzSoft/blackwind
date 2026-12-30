// SPDX-License-Identifier: MIT
//! What the user can choose about BlackWind.
//!
//!     bw-settings [--size WIDTHxHEIGHT] [--add-ons NAME,...]
//!
//! With `--add-ons`, exactly these count as installed. Both are for tests.
//!
//! Files say which sections there are, and on which pages; see [`spec`]. Those of BlackWind itself are in this
//! program, and the file only says where they go.
//!
//! Other programs can call `show`, with the id of a page or section in `section`: `input`, `typing`, or `APP/ID` for one
//! of an app.
mod apps;
mod lock;
mod monitors;
mod packs;
mod pages;
mod permissions;
mod reset;
mod search;
mod shortcuts;
mod spec;
mod wallpaper;

use bw_app::settings::{
    add_on, custom_accent, DesktopIcons, ACCENTS, HOVER_DELAYS, HOVER_MARGINS, LOCK_AFTER, TEXT_SIZES,
};
use bw_app::{map, themes, Action, Align, App, Id, Key, News, Origin, Press, Settings, SystemEvent, Ui, Value};
use bwbus::shortcuts::{keys_of, Chosen, START};
use pages::Pages;
use reset::{Reset, Undo};
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const CSS: &str = "
.page { padding: 14px 20px 20px }
.page-title > .title, .section > .title { margin: 4px 2px 0 }
.group { margin: 12px 2px 0; font-weight: bold; color: @accent }
.rule { min-height: 1px; background: @line }
.page > .dim, .section > .dim { margin: 0 2px }
.side { padding: 8px 0 8px 8px; min-width: 212px; max-width: 212px; background: @headerbar_bg; border-radius: 0 0 0 11px }
.side.fills { max-width: none; padding-right: 8px; border-radius: 0 0 11px 11px }
.side.strip { min-width: 48px; max-width: 48px }
.side entry { min-width: 148px }
window.maximized .side { border-radius: 0 }
.side .top { padding: 0 8px 4px 0 }
.side.strip .top { padding: 0 }
.side button { background: transparent; padding: 0 10px; min-height: 34px; border-radius: 7px 0 0 7px }
.side.fills button { border-radius: 7px }
.side.strip button { min-height: 32px }
.side button:hover { background: @control }
.side button.current { background: @window_bg; color: @accent; font-weight: bold }
.side.fills button.current { background: @control }
.side .symbol-button { min-width: 20px; border-radius: 7px }
.side .hit { padding: 5px 10px }
.side .nothing { margin: 8px 10px; opacity: 0.65 }
.side scroll button .dim { font-size: 85% }
.symbol { image-color: currentColor }
.card box.marked { background: alpha(@accent, 0.22); border-radius: 6px; margin: 0 -8px; padding: 9px 8px }
.marked { background: alpha(@accent, 0.22); border-radius: 6px }
.section > .resets { margin: 4px 2px 0; min-height: 26px }
.section > .group { margin: 12px 2px 0 }
button.small { padding: 0 10px; min-height: 24px }
button.main { background: @accent; color: @accent_fg }
.footer { padding: 8px 20px; border-top: 1px solid alpha(@window_fg, 0.14) }
.swatches { padding: 3px 0 }
.swatch { padding: 0; min-width: 30px; min-height: 30px; border-radius: 15px }
.more { font-size: 18px }
.adds { padding: 9px 0; border-top: none }
.swatch:checked { outline: 2px solid @window_fg }
.own-color { margin: 12px 0 9px }
.picker-preview { padding: 0; min-width: 28px; min-height: 28px; border-radius: 6px }
.violet, .violet:hover, .violet:checked { background: #8b6cff }
.blue, .blue:hover, .blue:checked { background: #3b82f6 }
.green, .green:hover, .green:checked { background: #22a06b }
.orange, .orange:hover, .orange:checked { background: #e8710a }
.number { min-width: 4.2em }
.themes { padding: 9px 0 }
.themes button.chosen { background: @accent; color: @accent_fg }
.question { padding: 12px 0; border-top: 1px solid @line }
.thumbnail { padding: 0; min-width: 142px; min-height: 80px; border-radius: 8px }
.suggested-accent { padding: 0; min-width: 26px; min-height: 26px; border-radius: 13px }
.status { margin: 0 2px }
.map { padding: 14px 0 6px }
.help { padding: 0 0 10px }
.monitor { padding: 0; border-radius: 6px; outline: 1px solid alpha(@window_fg, 0.2) }
.monitor.chosen { outline: 2px solid @accent }
.monitor.off { opacity: 0.45 }
.place { min-width: 4px; border-radius: 2px; background: @accent }
.origin { padding: 6px 2px 0; min-height: 32px }
.pictures { padding: 3px 0 9px }
.looks { padding: 12px 0 }
.looks > box { min-width: 142px; max-width: 142px }
.pictures button, .looks button { padding: 0; min-width: 142px; min-height: 80px; border-radius: 8px }
.pictures button.chosen, .looks button.chosen { outline: 3px solid @accent }
.pictures button .short { margin: 0 8px }
#lock-map { border-radius: 6px; outline: 1px solid alpha(@window_fg, 0.2) }
.plus { font-size: 26px }
#lock-map, .looks .plain {
    background: linear-gradient(160deg, mix(@window_bg, @accent, 0.34), @window_bg 60%, mix(@window_bg, black, 0.16));
}
.tile { padding: 0; border-radius: 6px; background: @control; outline: 1px solid alpha(@window_fg, 0.2) }
.tile.chosen { outline: 2px solid @accent }
.new-row { min-height: 4px; border-radius: 2px; background: @accent }
.moves { padding: 9px 0 }
.choices button:checked { background: @accent; color: @accent_fg }
.card > .rules { padding: 0 }
.rules > box { padding: 9px 0; border-top: 1px solid @line }
.rules > box:first-child { border-top: none }
.rules > .inside { padding: 0 0 9px 18px; border-top: none }
.inside > box { padding: 4px 0 }
.found { padding: 9px 0 }
.none { margin: 9px 0 }
.link { min-height: 44px; padding: 0 14px; background: @view_bg; border: 1px solid @line }
.link:hover { background: @control }
.experimental { color: @warning; font-weight: bold }
";

/// One with its value next to it.
struct Slider {
    row: Id,
    slider: Id,
    value: Id,
}

/// The user's own accent color
struct Custom {
    /// Shows the rest.
    more: Id,
    inside: Id,
    field: Id,
    /// What the color is called
    name: Id,
    add: Id,
}

impl Custom {
    /// The button for it goes to the other colors.
    fn new(ui: &mut Ui, card: Id, swatches: Id) -> Custom {
        let more = ui.empty_button(Press::Click);
        ui.set_label(more, "Custom color");
        ui.set_class(more, "swatch", true);
        ui.set_class(more, "more", true);
        let plus = ui.text("+");
        ui.set_expand(plus, true, true);
        ui.set_align(plus, Align::Center, Align::Center);
        ui.add(more, plus);
        ui.add(swatches, more);
        let inside = ui.column(0.0);
        ui.set_visible(inside, false);
        ui.add(card, inside);
        let field = ui.color_picker(0);
        ui.set_label(field, "Custom color");
        ui.set_class(field, "own-color", true);
        ui.add(inside, field);
        let row = ui.row(8.0);
        let preview = ui.text("");
        ui.set_class(preview, "picker-preview", true);
        let name = ui.text("");
        ui.set_expand(name, true, false);
        ui.set_align(name, Align::Fill, Align::Center);
        let add = ui.button("Add custom color");
        for part in [preview, name, add] {
            ui.add(row, part);
        }
        ui.set_class(row, "adds", true);
        ui.add(inside, row);
        Custom { more, inside, field, name, add }
    }

    fn color(&self, ui: &Ui) -> String {
        format!("#{:06X}", ui.color(self.field) & 0xff_ffff)
    }

    fn show(&self, ui: &mut Ui, accent: &str) {
        let color = ACCENTS.iter().find(|(name, _)| *name == accent).map_or(accent, |(_, color)| *color);
        let digits = color.trim_start_matches('#');
        ui.set_color(self.field, u32::from_str_radix(digits, 16).unwrap_or(0x8b_6cff));
        ui.set_text(self.name, &self.color(ui));
    }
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
        ui.set_text(self.value, &if unit.is_empty() { value.to_string() } else { format!("{value} {unit}") });
    }
}

struct Window {
    close: Id,
    pages: Pages,
    apps: apps::Card,
    monitors: monitors::Card,
    dark: Id,
    accents: Vec<Id>,
    custom_accents: Vec<String>,
    custom_buttons: Vec<Id>,
    custom: Custom,
    size: Slider,
    kana: Id,
    swap_escape: Id,
    caps_lock: Id,
    num_lock: Id,
    scroll_lock: Id,
    hover: Id,
    delay: Slider,
    margin: Slider,
    lock_after: Slider,
    lock_asleep: Id,
    on_lock: lock::Card,
    tiling: Id,
    reopen: Id,
    terminal: Id,
    wallpaper: wallpaper::Card,
    packs: packs::Card,
    permissions: permissions::Card,
    /// In the order of [`DesktopIcons::ALL`].
    icons: Vec<Id>,
    /// Holds a button for each theme.
    list: Id,
    themes: Vec<(Id, String)>,
    shortcuts: shortcuts::Card,
    name: Id,
    save: Id,
    front_ends: Optional,
    wine_driver: Optional,
    xdg_apps: Id,
    undos: Vec<(&'static str, Undo)>,
    reset_shortcuts: Reset,
    /// Holds what is below.
    footer: Id,
    /// Says what went wrong, or where something was saved.
    status: Id,
}

/// A switch for something that isn't always installed.
struct Optional {
    row: Id,
    switch: Id,
    is_here: bool,
}

impl Window {
    fn set_width(&mut self, ui: &mut Ui, width: u32, text_size: i64) {
        let is_narrow = self.pages.set_width(ui, width, text_size);
        for undo in self.undos.iter().map(|u| &u.1).chain(self.apps.undos()) {
            undo.set_narrow(ui, is_narrow);
        }
    }
}

impl Optional {
    fn show(&self, ui: &mut Ui, on: bool) {
        ui.set_on(self.switch, on);
        // It can be turned off in any case.
        ui.set_enabled(self.row, on || self.is_here);
    }
}

/// A line with a name, what it means, and something to change it with.
fn line(ui: &mut Ui, card: Id, name: &str, about: &str, control: Id) -> Id {
    let about = [(about, "dim")];
    line_with(ui, card, name, if about[0].0.is_empty() { &[] } else { &about }, control)
}

/// The same with several paragraphs, each with its style class.
fn line_with(ui: &mut Ui, card: Id, name: &str, about: &[(&str, &str)], control: Id) -> Id {
    let row = ui.row(16.0);
    let texts = ui.column(1.0);
    let title = ui.paragraph(name);
    ui.add(texts, title);
    for (text, class) in about {
        let about = ui.paragraph(text);
        ui.set_class(about, class, true);
        ui.add(texts, about);
    }
    ui.set_expand(texts, true, false);
    ui.set_align(texts, Align::Fill, Align::Center);
    ui.set_label(control, name);
    ui.add(row, texts);
    ui.add(row, control);
    ui.add(card, row);
    let about: Vec<&str> = about.iter().map(|a| a.0).collect();
    search::note(row, name, &about.join(" "));
    row
}

fn card(ui: &mut Ui, page: Id, title: &str) -> Id {
    let text = ui.text(title);
    ui.set_class(text, "title", true);
    ui.add(page, text);
    search::note(text, title, "");
    under(ui, page)
}

fn under(ui: &mut Ui, page: Id) -> Id {
    let card = ui.column(0.0);
    ui.set_class(card, "card", true);
    ui.add(page, card);
    card
}

fn custom_accents_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?.join("blackwind/custom-accents"))
}

fn load_custom_accents() -> Vec<String> {
    let Some(path) = custom_accents_path() else { return vec![] };
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    let mut colors = vec![];
    for color in text.lines().filter_map(custom_accent) {
        if !colors.contains(&color) {
            colors.push(color);
        }
        if colors.len() == 4 {
            break;
        }
    }
    colors
}

fn save_custom_accents(colors: &[String]) -> Result<()> {
    let path = custom_accents_path().ok_or_else(|| Error::other("there is no home folder"))?;
    let folder = path.parent().ok_or_else(|| Error::other("can't find the settings folder"))?;
    std::fs::create_dir_all(folder)?;
    let next = path.with_extension(format!("{}", std::process::id()));
    std::fs::write(&next, colors.join("\n") + "\n")?;
    std::fs::rename(next, path)
}

fn picker_css(ui: &mut Ui, w: &Window, settings: &Settings) {
    let mut css = format!("{}{}", settings.css(), CSS);
    for (i, color) in w.custom_accents.iter().enumerate() {
        css.push_str(&format!(
            ".custom-accent-{i}, .custom-accent-{i}:hover, .custom-accent-{i}:checked {{ background: {color} }}\n"
        ));
    }
    css.push_str(&w.packs.css());
    css.push_str(&format!(".picker-preview {{ background: {} }}\n", w.custom.color(ui)));
    for (i, button) in w.custom_buttons.iter().enumerate() {
        ui.set_visible(*button, i < w.custom_accents.len());
    }
    ui.set_css(Origin::App, &css);
}

/// The card of a section that only has one.
fn unit(ui: &mut Ui, pages: &Pages, id: &str) -> Id {
    card(ui, pages.holder(id), spec::UNITS.iter().find(|u| u.0 == id).map_or("", |u| u.1))
}

fn build(ui: &mut Ui, custom_accents: Vec<String>, chosen: &Chosen, has: &dyn Fn(&str) -> bool) -> Window {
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

    // Those next to the programs are ours.
    let mut folders: Vec<PathBuf> = bwos::data_folders().iter().map(|f| f.join("settings")).collect();
    folders.extend(add_on("settings"));
    let mut pages = Pages::new(ui, spec::all(&folders));
    // Each with the setting that it resets
    let mut undos = vec![];
    let mut can_reset = |ui: &mut Ui, row, setting| undos.push((setting, Undo::in_line(ui, row)));
    let monitors = monitors::Card::new(ui, pages.holder("monitors"));

    let typing = unit(ui, &pages, "typing");
    let kana = ui.switch(false);
    let row =
        line(ui, typing, "Kana input", "Latin letters become kana. Space changes to katakana, Enter accepts.", kana);
    can_reset(ui, row, "kana");
    let try_it = ui.entry("", "Type something");
    line(ui, typing, "Try it", "", try_it);
    let swap_escape = ui.switch(false);
    let row = line(ui, typing, "Swap Caps Lock and Escape", "In all apps", swap_escape);
    can_reset(ui, row, "swap-escape");

    let locks = unit(ui, &pages, "lock-keys");
    // Next to each other, or in several rows where there is little room
    let lock_row = ui.row(16.0);
    let switches = ui.flow(24.0);
    ui.set_expand(switches, true, false);
    ui.add(lock_row, switches);
    ui.add(locks, lock_row);
    let [caps_lock, num_lock, scroll_lock] = ["Caps Lock", "Num Lock", "Scroll Lock"].map(|name| {
        let (both, text, on) = (ui.row(10.0), ui.text(name), ui.switch(false));
        ui.set_align(text, Align::Start, Align::Center);
        ui.set_label(on, name);
        ui.add(both, text);
        ui.add(both, on);
        ui.add(switches, both);
        search::note(both, name, "After logging in");
        on
    });
    let undo_locks = Undo::new(ui, lock_row, "lock modifiers");

    let row = ui.row(8.0);
    ui.set_align(row, Align::End, Align::Center);
    let reset_shortcuts = reset::Reset::new(ui, row, "Shortcuts");
    let shortcuts = shortcuts::Card::new(ui, pages.holder("shortcuts"), row);
    // Other pages say it too, as it was when this window opened.
    let label = |id| keys_of(chosen, id).map(|k| shortcuts.label(&k));

    let windows = unit(ui, &pages, "windows");
    let hover = ui.switch(false);
    let row = line(ui, windows, "Select windows by hovering", "The window under the pointer gets the keyboard.", hover);
    can_reset(ui, row, "hover");
    let delay = Slider::new(ui, windows, ("Delay", "Before that happens"), HOVER_DELAYS, 50.0);
    can_reset(ui, delay.row, "hover-delay");
    let about = "At the edges of windows";
    let margin = Slider::new(ui, windows, ("Safe zone", about), HOVER_MARGINS, 2.0);
    can_reset(ui, margin.row, "hover-margin");
    let tiling = ui.switch(false);
    let about = label("tile").map(|k| format!("{k} changes it for the one you are on.")).unwrap_or_default();
    let row = line(ui, windows, "Tile windows on new workspaces", &about, tiling);
    can_reset(ui, row, "tiling");

    let lock = unit(ui, &pages, "lock");
    let about = "Without a key or the mouse. Not while something is full screen.";
    let lock_after = Slider::new(ui, lock, ("Lock by itself", about), LOCK_AFTER, 1.0);
    can_reset(ui, lock_after.row, "lock-after");
    let lock_asleep = ui.switch(true);
    let row = line(ui, lock, "Lock after sleep", "When the computer wakes up", lock_asleep);
    can_reset(ui, row, "lock-asleep");
    let on_lock = lock::Card::new(ui, pages.holder("lock-widgets"));

    let session = unit(ui, &pages, "login");
    let reopen = ui.switch(true);
    let row = line(ui, session, "Open apps again", "After logging in, where they were", reopen);
    can_reset(ui, row, "reopen");
    let terminal = ui.entry("", "Any");
    ui.set_align(terminal, Align::Fill, Align::Center);
    let keys = label("terminal").unwrap_or("the shortcut for it".into());
    let row = line(ui, session, "Terminal", &format!("The app in the launcher that {keys} starts"), terminal);
    can_reset(ui, row, "terminal");

    let common = pages.holder("common");
    let title = ui.text("Common settings");
    ui.set_class(title, "title", true);
    ui.add(common, title);
    let links = [
        ("Wallpaper", "wallpaper"),
        ("Monitors", "monitors"),
        ("App permissions", "permissions"),
        ("Keyboard shortcuts", "shortcuts"),
    ];
    for (name, section) in links {
        pages.link(ui, common, name, section);
    }

    let look = unit(ui, &pages, "style");
    let dark = ui.switch(true);
    let row = line(ui, look, "Dark style", "", dark);
    can_reset(ui, row, "dark");
    let size = Slider::new(ui, look, ("Text size", ""), TEXT_SIZES, 1.0);
    can_reset(ui, size.row, "text-size");
    let accent = unit(ui, &pages, "accent");
    let swatches = ui.flow(11.0);
    ui.set_class(swatches, "swatches", true);
    search::note(swatches, "Custom color", "For the accent");
    let mut accents = vec![];
    for (name, _) in ACCENTS {
        let b = ui.empty_button(Press::Radio);
        ui.set_class(b, "swatch", true);
        ui.set_class(b, name, true);
        ui.set_label(b, name);
        ui.add(swatches, b);
        accents.push(b);
    }
    let mut custom_buttons = vec![];
    for i in 0..4 {
        let b = ui.empty_button(Press::Radio);
        ui.set_class(b, "swatch", true);
        ui.set_class(b, &format!("custom-accent-{i}"), true);
        ui.set_label(b, &format!("Custom accent {}", i + 1));
        ui.set_visible(b, i < custom_accents.len());
        ui.add(swatches, b);
        custom_buttons.push(b);
    }
    // Its button is at the end.
    let row = ui.row(16.0);
    ui.set_expand(swatches, true, false);
    ui.add(row, swatches);
    ui.add(accent, row);
    let undo_accent = Undo::new(ui, row, "Accent color");
    let custom = Custom::new(ui, accent, swatches);
    let wallpaper = wallpaper::Card::new(ui, pages.holder("wallpaper"));

    let desktop = unit(ui, &pages, "desktop");
    let choices = ui.flow(4.0);
    ui.set_align(choices, Align::End, Align::Center);
    let mut icons = vec![];
    for (icons_on, _) in DesktopIcons::ALL {
        let button = ui.empty_button(Press::Radio);
        let label = ui.text(match icons_on {
            DesktopIcons::Nowhere => "Nowhere",
            DesktopIcons::Main => "Main monitor",
            DesktopIcons::All => "Everywhere",
        });
        ui.add(button, label);
        ui.add(choices, button);
        icons.push(button);
    }
    let row = line(ui, desktop, "Desktop icons", "", choices);
    can_reset(ui, row, "desktop-icons");

    let theme = unit(ui, &pages, "layouts");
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
    let packs = unit(ui, &pages, "themes");
    let packs = packs::Card::new(ui, packs);

    let permissions = permissions::Card::new(ui, pages.holder("permissions"));

    let other = unit(ui, &pages, "other-apps");
    let is_here = has("front-ends");
    let switch = ui.switch(false);
    let mut about = vec![
        ("EXPERIMENTAL", "experimental"),
        ("Spoofs common UI toolkits, so that apps made with them look like BlackWind. Some may not work.", "dim"),
        ("Counts for apps that you open from now on.", "dim"),
        ("Supported toolkits:", "dim"),
        ("•  GTK 4", "dim"),
    ];
    about.extend((!is_here).then_some(("Not installed", "dim")));
    let row = line_with(ui, other, "Unify user interface", &about, switch);
    can_reset(ui, row, "front-ends");
    let front_ends = Optional { row, switch, is_here };
    let is_here = has("wine-driver");
    let switch = ui.switch(false);
    let mut about = vec![
        ("Windows programs in Wine 9.0 or 11.23 use BlackWind's own driver instead of X11.", "dim"),
        ("It has no Direct3D, OpenGL or Vulkan yet, which most games need.", "dim"),
    ];
    about.extend((!is_here).then_some(("Not installed", "dim")));
    let row = line_with(ui, other, "Wine integration", &about, switch);
    can_reset(ui, row, "wine-driver");
    let wine_driver = Optional { row, switch, is_here };

    let sources = unit(ui, &pages, "app-list");
    let xdg_apps = ui.switch(true);
    let keys = label("terminal").unwrap_or("The shortcut for a terminal".into());
    let row = line(ui, sources, "XDG", &format!("Installed Linux apps. {keys} needs one of them."), xdg_apps);
    can_reset(ui, row, "xdg-apps");
    let bottles = ui.switch(false);
    let row = line(ui, sources, "Wine bottles", "Unimplemented", bottles);
    ui.set_enabled(row, false);

    let apps = apps::Card::new(ui, &pages);
    undos.push(("accent", undo_accent));
    undos.push(("lock-keys", undo_locks));

    let footer = ui.row(8.0);
    ui.set_class(footer, "footer", true);
    ui.set_align(footer, Align::Fill, Align::Center);
    let status = ui.paragraph("");
    ui.set_class(status, "status", true);
    ui.set_expand(status, true, false);
    ui.add(footer, status);
    ui.add(pages.content(), footer);
    ui.set_visible(footer, false);
    Window {
        close,
        pages,
        apps,
        monitors,
        dark,
        accents,
        custom_accents,
        custom_buttons,
        custom,
        size,
        kana,
        swap_escape,
        caps_lock,
        num_lock,
        scroll_lock,
        hover,
        delay,
        margin,
        lock_after,
        lock_asleep,
        on_lock,
        tiling,
        reopen,
        terminal,
        wallpaper,
        packs,
        permissions,
        icons,
        list,
        themes: vec![],
        shortcuts,
        name,
        save,
        front_ends,
        wine_driver,
        xdg_apps,
        undos,
        reset_shortcuts,
        footer,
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
    w.front_ends.show(ui, s.front_ends);
    w.wine_driver.show(ui, s.wine_driver);
    ui.set_on(w.xdg_apps, s.xdg_apps);
    w.size.show(ui, s.text_size, "px");
    ui.set_on(w.swap_escape, s.swap_escape);
    ui.set_on(w.caps_lock, s.caps_lock);
    ui.set_on(w.num_lock, s.num_lock);
    ui.set_on(w.scroll_lock, s.scroll_lock);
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
    for (button, (icons, _)) in w.icons.iter().zip(DesktopIcons::ALL) {
        ui.set_on(*button, icons == s.desktop_icons);
    }
    for (i, (name, _)) in ACCENTS.iter().enumerate() {
        ui.set_on(w.accents[i], *name == s.accent);
    }
    for (i, button) in w.custom_buttons.iter().enumerate() {
        ui.set_on(*button, w.custom_accents.get(i).is_some_and(|color| color == &s.accent));
    }
    w.custom.show(ui, &s.accent);
    for (setting, undo) in &w.undos {
        undo.show(ui, reset::without(setting, s) != *s);
    }
    w.reset_shortcuts.show(ui, reset::without("shortcuts", s) != *s);
}

/// Show what went wrong, if anything did.
fn say(app: &mut App, w: &Window, result: std::result::Result<(), String>) {
    app.ui().set_visible(w.footer, result.is_err());
    if let Err(why) = result {
        app.ui().set_text(w.status, &why);
    }
}

fn main() -> std::io::Result<()> {
    bwbus::until_session_ends(run())
}

fn run() -> std::io::Result<()> {
    let (mut size, mut add_ons) = ((960, 720), None);
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().unwrap_or_default();
        match (flag.as_str(), value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))) {
            ("--size", Some(s)) => size = s,
            ("--add-ons", _) => add_ons = Some(value),
            _ => return Err(Error::other("usage: bw-settings [--size WIDTHxHEIGHT] [--add-ons NAME,...]")),
        }
    }
    let has = |name: &str| match &add_ons {
        Some(names) => names.split(',').any(|n| n == name),
        None => add_on(name).is_some(),
    };
    let mut app = App::new("Settings", CSS, size.0, size.1)?;
    let settings = app.session.settings().clone();
    let mut w = build(app.ui(), load_custom_accents(), &settings.shortcuts, &has);
    list_themes(app.ui(), &mut w);
    // An older systemb has nothing to tell.
    if let Err(e) = app.session.call("systemb", "tell-permissions", map([])) {
        if e.kind() != ErrorKind::Other {
            return Err(e);
        }
    }
    w.permissions.refresh(&mut app)?;
    w.shortcuts.refresh(&mut app, &settings.shortcuts)?;
    show(app.ui(), &w, &settings);
    w.set_width(app.ui(), size.0, settings.text_size);
    w.monitors.refresh(&mut app);
    w.on_lock.set_monitors(&mut app, w.monitors.in_use(), &settings.lock);
    w.wallpaper.show(app.ui(), &settings.wallpaper);
    picker_css(app.ui(), &w, &settings);
    w.wallpaper.list(&mut app)?;
    app.session.find_pictures()?;
    w.packs.list(app.ui());
    w.packs.show(&mut app, &settings.wallpaper)?;
    loop {
        let (mut picture, mut recorded) = (None, None);
        let news = match w.packs.is_busy() {
            true => app.session.next(Some(Instant::now() + Duration::from_millis(50)))?,
            false => app.next_news()?,
        };
        if let Some(result) = w.packs.poll(&mut app)? {
            say(&mut app, &w, result);
        }
        let action = match news {
            News::Action(_, a) => a,
            News::Picture { path, image, .. } => {
                w.packs.arrived(app.ui(), &path, &image);
                // One from the entry is used once we know that it can be read.
                let Some(result) = w.wallpaper.arrived(app.ui(), path, image) else { continue };
                picture = Some(result);
                Action::Clicked(app.ui().root())
            }
            News::Pictures(paths) => {
                w.wallpaper.found(&mut app, paths)?;
                continue;
            }
            News::Call(call) => {
                if call.member == "show" {
                    let id = call.body.get("section").and_then(Value::str).unwrap_or_default().to_string();
                    let shown = w.pages.show(&mut app, &id);
                    app.session.reply(&call, shown.map(|()| map([])))?;
                    continue;
                }
                let is_answer = call.from == wallpaper::FILES && call.member == "files-chosen";
                let why = || "settings has no such method".to_string();
                let of_keys = call.from == "compositor" && call.member.starts_with("shortcut");
                let known = is_answer || of_keys || call.from == "systemb" && call.member == "permissions-changed";
                app.session.reply(&call, known.then(|| map([])).ok_or_else(why))?;
                if call.from == "systemb" && call.member == "permissions-changed" {
                    w.permissions.refresh(&mut app)?;
                }
                if call.member == "shortcut-recorded" && of_keys {
                    recorded = Some(call.body.clone());
                } else if of_keys {
                    w.shortcuts.refresh(&mut app, &Settings::load().shortcuts)?;
                }
                if is_answer {
                    match w.permissions.chosen(&mut app, &call.body)? {
                        Some(result) => say(&mut app, &w, result),
                        None if w.packs.chosen(&mut app, &call.body) => say(&mut app, &w, Ok(())),
                        None => w.wallpaper.chosen(&mut app, &call.body)?,
                    }
                }
                if recorded.is_none() {
                    continue;
                }
                Action::Clicked(app.ui().root())
            }
            News::Close(_) => break,
            News::Resized { width, .. } => {
                size.0 = width;
                let text_size = app.session.settings().text_size;
                w.set_width(app.ui(), width, text_size);
                continue;
            }
            News::Key(_, Key::Escape) => {
                w.pages.escape(app.ui());
                continue;
            }
            // The last one when there are other monitors.
            News::System(SystemEvent::Screen { .. }) => {
                w.monitors.refresh(&mut app);
                w.on_lock.set_monitors(&mut app, w.monitors.in_use(), &Settings::load().lock);
                continue;
            }
            _ => continue,
        };
        if w.pages.action(&mut app, &action) {
            continue;
        }
        if let Some(result) = w.apps.action(&mut app, &action) {
            say(&mut app, &w, result);
            continue;
        }
        // Other programs may have changed something since.
        let old = Settings::load();
        let mut s = old.clone();
        let mut status = None;
        if let Some(result) = w.monitors.action(&mut app, &action) {
            say(&mut app, &w, result);
            w.on_lock.set_monitors(&mut app, w.monitors.in_use(), &s.lock);
            continue;
        }
        if let Some(result) = w.permissions.action(&mut app, &action)? {
            say(&mut app, &w, result);
            continue;
        }
        let mut of_packs = false;
        match w.packs.action(&mut app, &action)? {
            Some(Ok(change)) => {
                of_packs = true;
                s.accent = change.accent.as_deref().and_then(custom_accent).unwrap_or(s.accent);
                s.wallpaper = change.wallpaper.unwrap_or(s.wallpaper);
                if change.themes {
                    if packs::is_gone(&s.wallpaper) {
                        s.wallpaper.clear();
                    }
                    w.wallpaper.show(app.ui(), &s.wallpaper);
                    w.wallpaper.list(&mut app)?;
                    w.packs.show(&mut app, &s.wallpaper)?;
                    // The page may have become longer.
                    w.packs.reveal(&mut app);
                    if let Action::Toggled(id, _) = action {
                        app.reveal(id);
                    }
                    // The same wallpaper may look different now.
                    drop(app.session.call("shell", "settings-changed", map([("pictures", true.into())])));
                }
                picker_css(app.ui(), &w, &old);
            }
            Some(Err(why)) => (of_packs, status) = (true, Some(why)),
            None => {}
        }
        let recorded_any = recorded.is_some();
        let mut of_keys = recorded_any;
        if let Some(body) = recorded {
            status = w.shortcuts.recorded(&body, &mut s.shortcuts);
        } else if let Some(said) = w.shortcuts.action(&mut app, &action, &mut s.shortcuts)? {
            // One without keys isn't there yet.
            s.shortcuts.retain(|k, v| !k.starts_with(START) || !v.is_empty());
            (of_keys, status) = (true, said);
        }
        if picture.is_none() {
            picture = w.wallpaper.action(&mut app, &action)?;
        }
        match action {
            _ if of_keys || of_packs => {}
            _ if w.on_lock.action(&mut app, &action, &mut s.lock) => {}
            _ if picture.is_some() => match picture.unwrap() {
                Ok(path) => {
                    s.wallpaper = path;
                    if let Err(e) = w.wallpaper.remember(&mut app, &s.wallpaper, &old.wallpaper) {
                        status = Some(format!("Can't save the wallpaper list: {e}"));
                    }
                }
                Err(why) => status = Some(why),
            },
            Action::Clicked(id) if id == w.custom.more => {
                let opens = !app.ui().is_visible(w.custom.inside);
                app.ui().set_visible(w.custom.inside, opens);
                if opens {
                    app.reveal(w.custom.inside);
                }
                continue;
            }
            Action::Clicked(id) if id == w.custom.add => {
                app.ui().set_visible(w.custom.inside, false);
                app.ui().focus(Some(w.custom.more));
                let color = w.custom.color(app.ui());
                let mut recent = w.custom_accents.clone();
                recent.retain(|old| old != &color);
                recent.insert(0, color.clone());
                recent.truncate(4);
                match save_custom_accents(&recent) {
                    Ok(()) => {
                        w.custom_accents = recent;
                        s.accent = color;
                    }
                    Err(e) => status = Some(format!("Can't save custom colors: {e}")),
                }
            }
            Action::Clicked(id) if id == w.close => break,
            Action::Clicked(id) if w.reset_shortcuts.is_of(id) => {
                if w.reset_shortcuts.clicked(app.ui(), id) == Some(true) {
                    s = reset::without("shortcuts", &s);
                }
            }
            Action::Clicked(id) if w.undos.iter().any(|u| u.1.button == id) => {
                let (setting, undo) = w.undos.iter().find(|u| u.1.button == id).expect("it was there");
                s = reset::without(setting, &s);
                // The button goes away.
                w.pages.begin(app.ui(), undo.row);
            }
            Action::Toggled(id, on) if id == w.dark => s.dark = on,
            Action::Toggled(id, on) if id == w.kana => s.kana = on,
            Action::Toggled(id, on) if id == w.swap_escape => s.swap_escape = on,
            Action::Toggled(id, on) if id == w.caps_lock => s.caps_lock = on,
            Action::Toggled(id, on) if id == w.num_lock => s.num_lock = on,
            Action::Toggled(id, on) if id == w.scroll_lock => s.scroll_lock = on,
            Action::Toggled(id, on) if id == w.hover => s.hover = on,
            Action::Toggled(id, on) if id == w.lock_asleep => s.lock_asleep = on,
            Action::Toggled(id, on) if id == w.tiling => s.tiling = on,
            Action::Toggled(id, on) if id == w.reopen => s.reopen = on,
            Action::Toggled(id, on) if id == w.front_ends.switch => s.front_ends = on,
            Action::Toggled(id, on) if id == w.wine_driver.switch => s.wine_driver = on,
            Action::Toggled(id, on) if id == w.xdg_apps => s.xdg_apps = on,
            Action::Toggled(id, _) if w.custom_buttons.contains(&id) => {
                if let Some(i) = w.custom_buttons.iter().position(|button| *button == id) {
                    if let Some(color) = w.custom_accents.get(i) {
                        s.accent = color.clone();
                    }
                }
            }
            Action::Toggled(id, _) if w.icons.contains(&id) => {
                let i = w.icons.iter().position(|button| *button == id).unwrap();
                s.desktop_icons = DesktopIcons::ALL[i].0;
            }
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
            Action::Changed(id) if id == w.custom.field => {
                let color = w.custom.color(app.ui());
                app.ui().set_text(w.custom.name, &color);
                picker_css(app.ui(), &w, &old);
                continue;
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
        if s.shortcuts != old.shortcuts || recorded_any {
            w.shortcuts.show(&mut app, &s.shortcuts)?;
        }
        if s != old {
            match s.save() {
                // There may be no shell to tell.
                Ok(()) => drop(app.session.call("shell", "settings-changed", map([]))),
                Err(e) => status = Some(format!("Can't save the settings: {e}")),
            }
            show(app.ui(), &w, &s);
            w.set_width(app.ui(), size.0, s.text_size);
            w.wallpaper.show(app.ui(), &s.wallpaper);
            if s.wallpaper != old.wallpaper {
                w.packs.show(&mut app, &s.wallpaper)?;
            }
            app.session.apply(s)?;
            let applied = app.session.settings().clone();
            picker_css(app.ui(), &w, &applied);
        }
        say(&mut app, &w, status.map_or(Ok(()), Err));
    }
    // What the user was asked about isn't wanted.
    w.packs.close(app.ui());
    Ok(())
}
