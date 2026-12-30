// SPDX-License-Identifier: MIT
//! What the user can choose about BlackWind.
//!
//!     bw-settings [--size WIDTHxHEIGHT] [--add-ons NAME,...]
//!
//! With `--add-ons`, exactly these count as installed. Both are for tests.
mod lock;
mod monitors;
mod packs;
mod permissions;
mod shortcuts;
mod wallpaper;

use bw_app::settings::{
    add_on, custom_accent, DesktopIcons, ACCENTS, HOVER_DELAYS, HOVER_MARGINS, LOCK_AFTER, TEXT_SIZES,
};
use bw_app::{map, themes, Action, Align, App, Id, News, Origin, Press, Settings, SystemEvent, Ui};
use bwbus::shortcuts::{keys_of, Chosen, START};
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;
use std::time::{Duration, Instant};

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
.question button.main { background: @accent; color: @accent_fg }
.thumbnail { padding: 0; min-width: 142px; min-height: 80px; border-radius: 8px }
.suggested-accent { padding: 0; min-width: 26px; min-height: 26px; border-radius: 13px }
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
#lock-map {
    border-radius: 6px; outline: 1px solid alpha(@window_fg, 0.2);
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
    field: Id,
    /// What the color is called
    name: Id,
    add: Id,
}

impl Custom {
    fn new(ui: &mut Ui, card: Id) -> Custom {
        let field = ui.color_picker(0);
        ui.set_label(field, "Custom accent");
        ui.set_class(field, "own-color", true);
        ui.add(card, field);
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
        ui.add(card, row);
        Custom { field, name, add }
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
    navigation: Vec<Id>,
    pages: Vec<Id>,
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
    reset: Id,
    /// Says what went wrong, or where something was saved.
    status: Id,
}

/// A switch for something that isn't always installed.
struct Optional {
    row: Id,
    switch: Id,
    is_here: bool,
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
    let title = ui.text(name);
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

const PAGE_NAMES: [&str; 8] =
    ["Displays", "Input", "Shortcuts", "Windows", "Session", "Appearance", "Permissions", "Integration"];

/// Each scrolls on its own. The first is the one to be seen.
fn page(ui: &mut Ui, pages: &mut Vec<Id>, title: &str) -> Id {
    let scroll = ui.scroll();
    ui.set_expand(scroll, true, true);
    ui.set_visible(scroll, pages.is_empty());
    ui.add(ui.root(), scroll);
    pages.push(scroll);
    let page = ui.column(10.0);
    ui.set_class(page, "page", true);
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

    // In a narrow window, such as a tile, they take several rows.
    let tabs = ui.flow(4.0);
    ui.set_class(tabs, "tabs", true);
    ui.add(ui.root(), tabs);
    let mut navigation = vec![];
    for name in PAGE_NAMES {
        let button = ui.button(name);
        ui.set_align(button, Align::Center, Align::Center);
        ui.set_label(button, name);
        ui.set_class(button, "current", name == "Displays");
        ui.add(tabs, button);
        navigation.push(button);
    }
    let mut pages = vec![];
    let display = page(ui, &mut pages, "Displays");
    let monitors = monitors::Card::new(ui, display);

    let input = page(ui, &mut pages, "Input");
    let typing = card(ui, input, "Typing");
    let kana = ui.switch(false);
    line(ui, typing, "Kana input", "Latin letters become kana. Space changes to katakana, Enter accepts.", kana);
    let try_it = ui.entry("", "Type something");
    line(ui, typing, "Try it", "", try_it);
    let swap_escape = ui.switch(false);
    line(ui, typing, "Swap Caps Lock and Escape", "In all apps", swap_escape);

    let locks = card(ui, input, "After logging in");
    let [caps_lock, num_lock, scroll_lock] = ["Caps Lock", "Num Lock", "Scroll Lock"].map(|name| {
        let on = ui.switch(false);
        line(ui, locks, name, "", on);
        on
    });

    let keys = page(ui, &mut pages, "Shortcuts");
    let shortcuts = shortcuts::Card::new(ui, keys);
    // Other pages say it too, as it was when this window opened.
    let label = |id| keys_of(chosen, id).map(|k| shortcuts.label(&k));

    let window_page = page(ui, &mut pages, "Windows");
    let windows = card(ui, window_page, "Window behavior");
    let hover = ui.switch(false);
    line(ui, windows, "Select windows by hovering", "The window under the pointer gets the keyboard.", hover);
    let delay = Slider::new(ui, windows, ("Delay", "Before that happens"), HOVER_DELAYS, 50.0);
    let about = "At the edges of windows";
    let margin = Slider::new(ui, windows, ("Safe zone", about), HOVER_MARGINS, 2.0);
    let tiling = ui.switch(false);
    let about = label("tile").map(|k| format!("{k} changes it for the one you are on.")).unwrap_or_default();
    line(ui, windows, "Tile windows on new workspaces", &about, tiling);

    let lock = card(ui, window_page, "Lock screen");
    let about = "Without a key or the mouse. Not while something is full screen.";
    let lock_after = Slider::new(ui, lock, ("Lock by itself", about), LOCK_AFTER, 1.0);
    let lock_asleep = ui.switch(true);
    line(ui, lock, "Lock after sleep", "When the computer wakes up", lock_asleep);
    let on_lock = lock::Card::new(ui, window_page);

    let session_page = page(ui, &mut pages, "Session");
    let session = card(ui, session_page, "Login");
    let reopen = ui.switch(true);
    line(ui, session, "Open apps again", "After logging in, where they were", reopen);
    let terminal = ui.entry("", "Any");
    ui.set_align(terminal, Align::Fill, Align::Center);
    let keys = label("terminal").unwrap_or("the shortcut for it".into());
    line(ui, session, "Terminal", &format!("The app in the launcher that {keys} starts"), terminal);

    let appearance = page(ui, &mut pages, "Appearance");
    let look = card(ui, appearance, "Style");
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
    line(ui, look, "Accent color", "Your last four custom colors stay here.", swatches);
    let size = Slider::new(ui, look, ("Text size", ""), TEXT_SIZES, 1.0);
    let custom = card(ui, appearance, "Custom accent");
    let custom = Custom::new(ui, custom);
    let wallpaper = wallpaper::Card::new(ui, appearance);

    let desktop = card(ui, appearance, "Desktop");
    let choices = ui.row(4.0);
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
    line(ui, desktop, "Icons", "", choices);

    let theme = card(ui, appearance, "Themes");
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
    let packs = packs::Card::new(ui, theme);

    let allowed = page(ui, &mut pages, "Permissions");
    let permissions = permissions::Card::new(ui, allowed);

    let integration = page(ui, &mut pages, "Integration");
    let other = card(ui, integration, "Other apps");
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
    let front_ends = Optional { row, switch, is_here };
    let is_here = has("wine-driver");
    let switch = ui.switch(false);
    let mut about = vec![
        ("Windows programs in Wine 9.0 or 11.23 use BlackWind's own driver instead of X11.", "dim"),
        ("It has no Direct3D, OpenGL or Vulkan yet, which most games need.", "dim"),
    ];
    about.extend((!is_here).then_some(("Not installed", "dim")));
    let row = line_with(ui, other, "Wine integration", &about, switch);
    let wine_driver = Optional { row, switch, is_here };

    let sources = card(ui, integration, "App list");
    let xdg_apps = ui.switch(true);
    let keys = label("terminal").unwrap_or("The shortcut for a terminal".into());
    line(ui, sources, "XDG", &format!("Installed Linux apps. {keys} needs one of them."), xdg_apps);
    let bottles = ui.switch(false);
    let row = line(ui, sources, "Wine bottles", "Unimplemented", bottles);
    ui.set_enabled(row, false);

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
        pages,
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
}

/// Show what went wrong, if anything did.
fn say(app: &mut App, status: Id, result: std::result::Result<(), String>) {
    app.ui().set_visible(status, result.is_err());
    if let Err(why) = result {
        app.ui().set_text(status, &why);
        app.reveal(status);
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
    w.monitors.refresh(&mut app);
    w.on_lock.set_monitors(&mut app, w.monitors.in_use(), &settings.lock);
    w.wallpaper.show(app.ui(), &settings.wallpaper);
    picker_css(app.ui(), &w, &settings);
    w.wallpaper.list(&mut app)?;
    w.packs.list(app.ui());
    loop {
        let (mut picture, mut recorded) = (None, None);
        let news = match w.packs.is_busy() {
            true => app.session.next(Some(Instant::now() + Duration::from_millis(50)))?,
            false => app.next_news()?,
        };
        if let Some(result) = w.packs.poll(&mut app)? {
            say(&mut app, w.status, result);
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
            News::Call(call) => {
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
                        Some(result) => say(&mut app, w.status, result),
                        None if w.packs.chosen(&mut app, &call.body) => say(&mut app, w.status, Ok(())),
                        None => w.wallpaper.chosen(&mut app, &call.body)?,
                    }
                }
                if recorded.is_none() {
                    continue;
                }
                Action::Clicked(app.ui().root())
            }
            News::Close(_) => break,
            // The last one when there are other monitors.
            News::System(SystemEvent::Screen { .. }) => {
                w.monitors.refresh(&mut app);
                w.on_lock.set_monitors(&mut app, w.monitors.in_use(), &Settings::load().lock);
                continue;
            }
            _ => continue,
        };
        // Other programs may have changed something since.
        let old = Settings::load();
        let mut s = old.clone();
        let mut status = None;
        if let Some(result) = w.monitors.action(&mut app, &action) {
            say(&mut app, w.status, result);
            w.on_lock.set_monitors(&mut app, w.monitors.in_use(), &s.lock);
            continue;
        }
        if let Some(result) = w.permissions.action(&mut app, &action)? {
            say(&mut app, w.status, result);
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
            Action::Clicked(id) if w.navigation.contains(&id) => {
                let selected = w.navigation.iter().position(|button| *button == id).unwrap();
                select_page(app.ui(), &w, selected);
                continue;
            }
            Action::Clicked(id) if id == w.custom.add => {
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
            Action::Clicked(id) if id == w.reset => {
                let Settings { desktop, wallpaper, panels, hub, loose, lock, mut shortcuts, .. } = s;
                shortcuts.retain(|what, _| what.starts_with(START));
                s = Settings { desktop, wallpaper, panels, hub, loose, lock, shortcuts, ..Default::default() }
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
            w.wallpaper.show(app.ui(), &s.wallpaper);
            app.session.apply(s)?;
            let applied = app.session.settings().clone();
            picker_css(app.ui(), &w, &applied);
        }
        app.ui().set_visible(w.status, status.is_some());
        if let Some(status) = status {
            app.ui().set_text(w.status, &status);
            app.reveal(w.status);
        }
    }
    // What the user was asked about isn't wanted.
    w.packs.close(app.ui());
    Ok(())
}
