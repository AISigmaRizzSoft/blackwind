// SPDX-License-Identifier: MIT
//! Reads and writes the user's settings, and makes style sheets of them.
use crate::{panels, themes};
use interface::panels::MAX_WIDGETS;
use interface::settings::{
    custom_accent, DesktopIcons, Settings, ACCENTS, HOVER_DELAYS, HOVER_MARGINS, LOCK_AFTER, TEXT_SIZES,
};
use interface::widgets::{standard_lock, Kind, Placed};
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use yaml_rust2::{Yaml, YamlLoader};

const LIGHT: &str = "
    @define-color window_bg #f7f5fc;
    @define-color window_fg #231e33;
    @define-color view_bg #ffffff;
    @define-color headerbar_bg #ece8f6;
    @define-color warning #946200;
";

/// 1: before there was a tray. 2: before there were workspaces.
pub const VERSION: i64 = 4;
const MOST_SHORTCUTS: usize = 500;

/// Unknown or wrong entries are ignored, so that old and new versions can
/// share a file.
fn parse(text: &str) -> Settings {
    let mut s = Settings::default();
    let docs = YamlLoader::load_from_str(text).unwrap_or_default();
    let Some(y) = docs.first() else { return s };
    read_look(&mut s, y);
    s.kana = y["kana"].as_bool().unwrap_or(s.kana);
    s.swap_escape = y["swap-escape"].as_bool().unwrap_or(s.swap_escape);
    s.caps_lock = y["caps-lock"].as_bool().unwrap_or(s.caps_lock);
    s.num_lock = y["num-lock"].as_bool().unwrap_or(s.num_lock);
    s.scroll_lock = y["scroll-lock"].as_bool().unwrap_or(s.scroll_lock);
    s.hover = y["hover"].as_bool().unwrap_or(s.hover);
    s.hover_delay = y["hover-delay"].as_i64().filter(|t| HOVER_DELAYS.contains(t)).unwrap_or(s.hover_delay);
    s.hover_margin = y["hover-margin"].as_i64().filter(|m| HOVER_MARGINS.contains(m)).unwrap_or(s.hover_margin);
    s.lock_after = y["lock-after"].as_i64().filter(|m| LOCK_AFTER.contains(m)).unwrap_or(s.lock_after);
    s.lock_asleep = y["lock-asleep"].as_bool().unwrap_or(s.lock_asleep);
    s.tiling = y["tiling"].as_bool().unwrap_or(s.tiling);
    s.reopen = y["reopen"].as_bool().unwrap_or(s.reopen);
    s.terminal = y["terminal"].as_str().unwrap_or_default().into();
    let pairs = y["shortcuts"].as_hash().into_iter().flatten();
    s.shortcuts =
        pairs.filter_map(|(k, v)| Some((k.as_str()?.into(), v.as_str()?.into()))).take(MOST_SHORTCUTS).collect();
    s.front_ends = y["front-ends"].as_bool().unwrap_or(s.front_ends);
    s.wine_driver = y["wine-driver"].as_bool().unwrap_or(s.wine_driver);
    s.xdg_apps = y["xdg-apps"].as_bool().unwrap_or(s.xdg_apps);
    s.wallpaper = y["wallpaper"].as_str().unwrap_or_default().into();
    let apps = y["desktop"].as_vec().map(Vec::as_slice).unwrap_or_default();
    s.desktop = apps.iter().filter_map(|a| Some(a.as_str()?.to_string())).collect();
    let icons = |name: &str| DesktopIcons::ALL.iter().find(|(_, n)| *n == name);
    s.desktop_icons = y["desktop-icons"].as_str().and_then(icons).map_or(s.desktop_icons, |(i, _)| *i);
    s.text_size = y["text-size"].as_i64().filter(|t| TEXT_SIZES.contains(t)).unwrap_or(s.text_size);
    if let Some(lock) = panels::parse_placed(&y["lock-screen"]) {
        s.lock = safe_lock(lock);
    }
    s.theme = y["theme"].as_str().unwrap_or_default().into();
    s
}

/// Only what may be on the lock screen, and the password exactly once.
fn safe_lock(mut all: Vec<Placed>) -> Vec<Placed> {
    let mut passwords = 0;
    all.retain(|p| {
        let is_password = p.widget.kind == Kind::Password;
        passwords += is_password as usize;
        p.widget.kind.is_safe_locked() && !(is_password && passwords > 1)
    });
    if passwords == 0 {
        all.truncate(MAX_WIDGETS - 1);
        all.extend(standard_lock().into_iter().filter(|p| p.widget.kind == Kind::Password));
    }
    all
}

/// The part that themes have too.
pub fn read_look(s: &mut Settings, y: &Yaml) {
    s.dark = y["dark"].as_bool().unwrap_or(s.dark);
    if let Some(a) = y["accent"].as_str() {
        if ACCENTS.iter().any(|(n, _)| *n == a) {
            s.accent = a.into();
        } else if let Some(color) = custom_accent(a) {
            s.accent = color;
        }
    }
    if let Some(p) = panels::parse(&y["panels"]) {
        s.panels = p;
        // Older files couldn't say whether there should be one.
        let version = y["version"].as_i64().unwrap_or(1);
        if version < 2 {
            panels::add_tray(&mut s.panels);
        }
        if version < 3 {
            panels::add_workspaces(&mut s.panels);
        }
        if version < 4 {
            panels::add_hub(&mut s.panels);
        }
    }
    if let Some(hub) = panels::parse_widgets(&y["quick-settings"], Kind::fits_hub) {
        s.hub = hub;
    }
    if let Some(mut loose) = panels::parse_placed(&y["desktop-widgets"]) {
        loose.retain(|p| p.widget.kind.fits_desktop());
        s.loose = loose;
    }
}

fn write(s: &Settings) -> String {
    let Settings { dark, accent, text_size, kana, front_ends, wallpaper, desktop, theme, .. } = s;
    let Settings {
        swap_escape,
        caps_lock,
        num_lock,
        scroll_lock,
        hover,
        hover_delay,
        hover_margin,
        lock_after,
        lock_asleep,
        tiling,
        reopen,
        terminal,
        shortcuts,
        desktop_icons,
        wine_driver,
        xdg_apps,
        lock,
        ..
    } = s;
    let icons = DesktopIcons::ALL.iter().find(|(i, _)| i == desktop_icons).map_or("main", |(_, name)| *name);
    let shortcuts: Vec<String> = shortcuts.iter().map(|(k, v)| format!("{}: {}", quote(k), quote(v))).collect();
    let desktop: Vec<String> = desktop.iter().map(|a| quote(a)).collect();
    format!(
        "version: {VERSION}\ndark: {dark}\naccent: {}\ntext-size: {text_size}\nkana: {kana}\nfront-ends: {front_ends}\n\
         wine-driver: {wine_driver}\nxdg-apps: {xdg_apps}\n\
         swap-escape: {swap_escape}\ncaps-lock: {caps_lock}\nnum-lock: {num_lock}\nscroll-lock: {scroll_lock}\n\
         hover: {hover}\nhover-delay: {hover_delay}\nhover-margin: {hover_margin}\n\
         lock-after: {lock_after}\nlock-asleep: {lock_asleep}\ntiling: {tiling}\nreopen: {reopen}\nterminal: {}\n\
         shortcuts: {{{}}}\n\
         wallpaper: {}\ndesktop: [{}]\ndesktop-icons: {icons}\ntheme: {}\n\
         lock-screen: {}\n{}",
        quote(accent),
        quote(terminal),
        shortcuts.join(", "),
        quote(wallpaper),
        desktop.join(", "),
        quote(theme),
        panels::write_placed(lock),
        write_layout(s)
    )
}

/// The panels, the quick settings, and what is on the desktop
pub(crate) fn write_layout(s: &Settings) -> String {
    let (hub, loose) = (panels::write_widgets(&s.hub), panels::write_placed(&s.loose));
    format!("quick-settings: {hub}\ndesktop-widgets: {loose}\n{}", panels::write(&s.panels))
}

pub fn load() -> Settings {
    let text = folder().and_then(|f| std::fs::read_to_string(f.join("settings.yaml")).ok());
    parse(&text.unwrap_or_default())
}

pub fn save(s: &Settings) -> Result<()> {
    save_in(s, &folder().ok_or_else(|| Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?)
}

fn save_in(s: &Settings, folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    // Replaced in one step, so nobody reads half a file.
    let new = folder.join(format!("settings.yaml.{}", std::process::id()));
    std::fs::write(&new, write(s))?;
    std::fs::rename(&new, folder.join("settings.yaml"))
}

/// Style sheets of the theme and of the user.
pub fn theme_css(s: &Settings) -> String {
    let own = folder().and_then(|f| std::fs::read_to_string(f.join("theme.css")).ok()).unwrap_or_default();
    let theme = themes::css(&s.theme);
    if theme.is_empty() || own.is_empty() {
        return theme + &own;
    }
    format!("{theme}\n{own}")
}

/// Colors and text size as a style sheet.
pub fn css(s: &Settings) -> String {
    let accent = ACCENTS
        .iter()
        .find(|(n, _)| *n == s.accent)
        .map_or_else(|| custom_accent(&s.accent).unwrap_or_else(|| ACCENTS[0].1.into()), |(_, color)| (*color).into());
    let colors = if s.dark { "" } else { LIGHT };
    format!("{colors}@define-color accent {accent};\nwindow {{ font-size: {}px }}\n", s.text_size)
}

/// Text as YAML, whatever is in it.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

pub(crate) fn folder() -> Option<PathBuf> {
    let var = |n| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?.join("blackwind"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use interface::panels::{Edge, On, Panel};
    use interface::widgets::Widget;

    #[test]
    fn files() {
        let s = Settings {
            dark: false,
            accent: "green".into(),
            text_size: 20,
            kana: true,
            front_ends: true,
            wine_driver: true,
            xdg_apps: false,
            swap_escape: true,
            caps_lock: true,
            num_lock: true,
            scroll_lock: true,
            hover: true,
            hover_delay: 0,
            hover_margin: 60,
            lock_after: 15,
            lock_asleep: false,
            tiling: true,
            reopen: false,
            terminal: "foot: #1".into(),
            shortcuts: [("close".into(), String::new()), ("app:a \"b\"/c: d".into(), "Super+W".into())].into(),
            desktop_icons: DesktopIcons::Nowhere,
            ..Default::default()
        };
        let s = Settings { wallpaper: "/a \"b\"\\: é\n#".into(), desktop: vec!["x y".into(), "yes".into()], ..s };
        let app = |id: &str| Widget::from(Kind::App(id.into()));
        let time = Widget::from(Kind::Clock).with("time");
        let widgets = vec![Kind::Space.into(), app("a: \"b\""), time.clone(), Kind::Session.into()];
        let panels = vec![
            Panel { edge: Edge::Left, monitor: On::Only("a: \"b".into()), full: false, hides: true, widgets },
            Panel { edge: Edge::Top, monitor: On::All, full: true, hides: false, widgets: vec![] },
        ];
        let hub = vec![Widget::from(Kind::Audio).with("microphone"), Kind::Dark.into()];
        let place = |widget: Widget, monitor: On| Placed { widget, monitor, at: (0, 1000) };
        let loose = vec![place(app("a: \"b\""), On::All), place(Kind::Audio.into(), On::Only("a: \"b".into()))];
        let password = place(Kind::Password.into(), On::Main);
        let lock = vec![password.clone(), place(Widget::from(Kind::Clock).with("time"), On::All)];
        let s = Settings { theme: "My: own".into(), panels, hub, loose, lock, ..s };
        assert_eq!(parse(&write(&s)), s);
        assert_eq!(
            parse("text-size: 999\nhover-delay: -1\nhover-margin: 61\nlock-after: 61\naccent: [1]\ndesktop-icons: up\nfuture: 1"),
            Settings::default()
        );
        for broken in ["", ": : :", "- 1", "\"", "dark: maybe"] {
            assert_eq!(parse(broken), Settings::default(), "{broken}");
        }
        let none = Settings { panels: vec![], hub: vec![], ..Default::default() };
        assert_eq!(parse(&write(&none)), none);
        let some = "version: 4\npanels: [5, {edge: up}, {edge: top, parts: [{clock: time}, future, {app: 1}, {app: x}, {5: 5}]}]\n\
                    quick-settings: [{clock: future}, {audio: 1}, {lock: name}]";
        let widgets = vec![time, app("x")];
        assert_eq!(
            parse(some).panels,
            [Panel { edge: Edge::Top, monitor: On::Main, full: true, hides: false, widgets }]
        );
        let hub = [Kind::Clock.into(), Kind::Audio.into(), Widget { kind: Kind::Lock, variant: Some(1) }];
        assert_eq!(parse(some).hub, hub);
        // Nothing on the lock screen that isn't for there, and always the password, once.
        let lock = |list: &str| parse(&format!("lock-screen: [{list}]")).lock;
        assert_eq!(lock(""), [standard_lock().remove(1)]);
        let twice = lock(
            "{widget: history, at: [0, 0]}, {widget: {app: x}, at: [0, 0]}, {widget: password, at: [-5, 9999]}, \
                          {widget: password, at: [5, 5]}, {widget: clock}",
        );
        assert_eq!(twice, [Placed { at: (0, 1000), ..password }]);
        let elsewhere = "panels: [{edge: top, parts: [password]}]\nquick-settings: [password, windows]\n\
                         desktop-widgets: [{widget: password, at: [1, 1]}, {widget: space, at: [1, 1]}]";
        let s2 = parse(&format!("version: 4\n{elsewhere}"));
        assert_eq!((s2.panels[0].widgets.len(), s2.hub.len(), s2.loose.len()), (0, 0, 0));
        let old = |parts: &str| {
            let all = parse(&format!("panels: [{{edge: left}}, {{edge: top, parts: [{parts}]}}]")).panels;
            all.into_iter().map(|p| p.widgets.into_iter().map(|w| w.kind).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        assert_eq!(old("launcher")[1], [Kind::Launcher, Kind::Workspaces]);
        assert_eq!(old("clock, session")[0], [Kind::Workspaces]);
        assert_eq!(old("clock, session")[1], [Kind::Tray, Kind::Clock, Kind::Hub]);
        assert_eq!(old("session, tray")[1], [Kind::Hub, Kind::Tray]);
        assert_eq!(old("session, quick-settings, tray")[1], [Kind::Session, Kind::Hub, Kind::Tray]);
        assert_eq!((&old("space")[0][..], old("space")[1].len()), (&[Kind::Workspaces, Kind::Tray][..], 1));
        let dir = std::env::temp_dir().join(format!("bw-settings-{}", std::process::id()));
        save_in(&s, &dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
