// SPDX-License-Identifier: MIT
//! Offers installed Linux apps to systemb, so that the launcher shows them.
//!
//!     bw-linux-apps [--terminal COMMAND]
//!     bw-linux-apps --start COMMAND...
//!
//! This is the only part of BlackWind that knows about `.desktop` files and
//! icon themes. It needs the `apps` grant, runs once and exits. Apps get the
//! environment that the session file sets for this program, so that is the place
//! for `WAYLAND_DISPLAY`. Apps for the terminal are only offered with
//! `--terminal`, which is put in front of their command.
//!
//! If the user doesn't want these apps in the launcher, it offers none. systemb
//! runs it again when that changes.
//!
//! The second form is how the launcher starts each of them. If the user wants
//! other apps to have BlackWind's theme, it puts the folder `front-ends` first
//! in `LD_LIBRARY_PATH`. That has the stand-ins for toolkits, and nothing else.
//! If Wine should use our driver, a stand-in for `wine` that sees to that comes
//! first in `PATH`. Then it becomes the app. The settings are read each time, so
//! they count for the next app that is opened.
use bw_app::settings::{add_on, Settings};
use bwbus::{map, until_session_ends, Bus, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

const PAGE: usize = 50;

#[derive(Debug, PartialEq)]
struct App {
    id: String,
    name: String,
    icon: String,
    command: Vec<String>,
    /// The kinds of links that it opens, such as `steam`.
    links: Vec<String>,
    /// The id of the app that this only opens a link in.
    opens_in: String,
    /// The file that runs when only this app does. May be empty.
    program: String,
}

/// The main section of a desktop file.
fn entries(text: &str) -> BTreeMap<&str, &str> {
    text.lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect()
}

/// Undo the escapes that any value may have.
fn unescape(text: &str) -> String {
    let (mut out, mut chars) = (String::new(), text.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                // Not an escape at this level.
                Some(c) => out.extend(['\\', c]),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

/// Split a command line, and drop the places for files to open.
fn command(exec: &str, name: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quoted) = (vec![], None::<String>, false);
    let exec = unescape(exec);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().extend(chars.next()),
            ' ' | '\t' if !quoted => words.extend(word.take()),
            '%' => match chars.next()? {
                '%' => word.get_or_insert_default().push('%'),
                'c' => word.get_or_insert_default().push_str(name),
                // Files, and things nobody uses any more.
                _ => {}
            },
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    (!quoted && !words.is_empty()).then_some(words)
}

/// Where a program is, if it is installed.
fn installed(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        return Some(program.into()).filter(|p: &PathBuf| p.is_file());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).map(|p| p.join(program)).find(|p| p.is_file())
}

/// The file that runs when this app does, to know it when something else starts it. None if it gets arguments, as it
/// may be an app only together with these, such as `python3 app.py`. For a script, it's one that nothing ever runs.
fn own_program(command: &[String]) -> Option<String> {
    let [program] = command else { return None };
    std::fs::canonicalize(installed(program)?).ok()?.into_os_string().into_string().ok()
}

fn parse(id: &str, text: &str, terminal: &[String], languages: &[String]) -> Option<App> {
    let e = entries(text);
    let yes = |k| e.get(k) == Some(&"true");
    let list = |k: &str| e.get(k).map(|v| v.split(';').any(|d| d == "BlackWind"));
    let hidden =
        yes("Hidden") || yes("NoDisplay") || list("OnlyShowIn") == Some(false) || list("NotShowIn") == Some(true);
    if e.get("Type") != Some(&"Application") || hidden {
        return None;
    }
    let translated = languages.iter().find_map(|l| e.get(format!("Name[{l}]").as_str()));
    let name = unescape(translated.or(e.get("Name"))?);
    let mut command = command(e.get("Exec")?, &name)?;
    let needed = e.get("TryExec").copied().unwrap_or(&command[0]);
    installed(needed)?;
    let program = own_program(&command).unwrap_or_default();
    if yes("Terminal") {
        if terminal.is_empty() {
            return None;
        }
        command = [terminal, &command].concat();
    }
    let types = e.get("MimeType").copied().unwrap_or_default().split(';');
    let links = types.filter_map(|t| Some(t.trim().strip_prefix("x-scheme-handler/")?.to_string())).collect();
    Some(App {
        id: id.into(),
        name,
        icon: e.get("Icon").copied().unwrap_or_default().into(),
        command,
        links,
        opens_in: String::new(),
        program,
    })
}

/// The kind of a link, such as `steam` for `steam://rungameid/1`.
fn kind_of_link(word: &str) -> Option<&str> {
    let (kind, _) = word.split_once(':')?;
    let is_plain = kind.len() > 1 && kind.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    (is_plain && kind.starts_with(|c: char| c.is_ascii_alphabetic())).then_some(kind)
}

/// Shortcuts to Steam's games only give Steam a link. If it doesn't run yet, their process becomes Steam, and stays
/// that when the game is closed.
fn opens_in<'a>(app: &App, all: &'a [App]) -> Option<&'a str> {
    let args = app.command.iter().skip(1);
    let (place, kind) = args.enumerate().find_map(|(i, w)| Some((i + 1, kind_of_link(w)?)))?;
    let has_link = |a: &App| a.command.iter().skip(1).any(|w| kind_of_link(w).is_some());
    let can = |a: &&App| a.id != app.id && !has_link(a) && a.links.iter().any(|l| l.eq_ignore_ascii_case(kind));
    let program = |a: &App| Path::new(&a.command[0]).file_name().map(OsStr::to_owned);
    let is_same = |a: &&App| program(a) == program(app) && app.command[1..place].starts_with(&a.command[1..]);
    if let Some(same) = all.iter().filter(can).find(is_same) {
        return Some(&same.id);
    }
    // Many programs get the address of a web page without being a browser.
    let mut others = all.iter().filter(can).filter(|_| !["http", "https", "file"].contains(&kind));
    others.next().filter(|_| others.next().is_none()).map(|a| a.id.as_str())
}

/// The PNG file for an icon. Vector icons aren't supported yet.
fn find_icon(icon: &str, data: &[PathBuf]) -> String {
    let good = |p: &Path| p.extension().is_some_and(|e| e == "png") && p.is_file();
    if icon.starts_with('/') {
        return if good(Path::new(icon)) { icon.into() } else { String::new() };
    }
    if icon.is_empty() || icon.contains('/') {
        return String::new();
    }
    let sizes = ["64x64", "128x128", "48x48", "256x256", "96x96", "512x512", "32x32"];
    let themed =
        sizes.iter().flat_map(|s| data.iter().map(move |d| d.join(format!("icons/hicolor/{s}/apps/{icon}.png"))));
    let loose = data.iter().map(|d| d.join(format!("pixmaps/{icon}.png")));
    themed.chain(loose).find(|p| good(p)).and_then(|p| p.to_str().map(String::from)).unwrap_or_default()
}

/// Desktop files in a folder and those below it, with their ids.
fn files(folder: &Path, prefix: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, name) = (f.path(), f.file_name().to_string_lossy().into_owned());
        if let Some(id) = name.strip_suffix(".desktop") {
            out.push((format!("{prefix}{id}"), path));
        } else if depth > 0 && path.is_dir() {
            files(&path, &format!("{prefix}{name}-"), depth - 1, out);
        }
    }
}

/// `de_AT.UTF-8` means `de_AT`, then `de`.
fn languages() -> Vec<String> {
    let set = |n| std::env::var(n).ok().filter(|v| !v.is_empty());
    let locale = set("LC_ALL").or_else(|| set("LC_MESSAGES")).or_else(|| set("LANG")).unwrap_or_default();
    let locale = locale.split(['.', '@']).next().unwrap_or_default();
    let mut list = vec![locale.to_string()];
    list.extend(locale.split_once('_').map(|(l, _)| l.to_string()));
    list
}

fn find(terminal: &[String]) -> Vec<App> {
    let set = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty());
    let home =
        set("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(".local/share")));
    let system = set("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let data: Vec<PathBuf> = home.into_iter().chain(std::env::split_paths(&system)).collect();
    let languages = languages();
    // The first file with an id counts, even if it only hides the app.
    let mut apps = BTreeMap::new();
    for d in &data {
        let mut list = vec![];
        files(&d.join("applications"), "", 3, &mut list);
        for (id, path) in list {
            apps.entry(id).or_insert(path);
        }
    }
    let mut apps: Vec<App> = apps
        .iter()
        .filter_map(|(id, path)| parse(id, &std::fs::read_to_string(path).ok()?, terminal, &languages))
        .map(|a| App { icon: find_icon(&a.icon, &data), ..a })
        .collect();
    let others: Vec<_> = apps.iter().map(|a| opens_in(a, &apps).unwrap_or_default().to_string()).collect();
    apps.iter_mut().zip(others).for_each(|(a, other)| a.opens_in = other);
    apps
}

/// Search in this folder before all others.
fn first(folder: &Path, others: Option<&OsStr>) -> OsString {
    let mut path = folder.as_os_str().to_owned();
    // An empty entry would mean the current folder.
    if let Some(others) = others.filter(|o| !o.is_empty()) {
        path.push(":");
        path.push(others);
    }
    path
}

/// Some apps do things only on the desktops that they know, though ours can do them too.
/// Flameshot asks nobody for a picture otherwise. Others must not think that this is GNOME.
fn desktop_for(program: &str) -> Option<&'static str> {
    (Path::new(program).file_name()? == "flameshot").then_some("BlackWind:GNOME")
}

/// Become an app. Returns only if that doesn't work.
fn start(command: &[String]) -> std::io::Result<()> {
    const LIBRARIES: &str = "LD_LIBRARY_PATH";
    const PROGRAMS: &str = "PATH";
    let (program, args) = command.split_first().ok_or(std::io::Error::other("--start needs a command"))?;
    let mut env = vec![];
    let settings = Settings::load();
    if settings.front_ends {
        match add_on("front-ends") {
            Some(folder) => env.push((LIBRARIES, first(&folder, std::env::var_os(LIBRARIES).as_deref()))),
            None => eprintln!("linux-apps: there are no front ends, so {program} keeps its own look"),
        }
    }
    if settings.wine_driver {
        match add_on("wine-driver") {
            Some(folder) => env.push((PROGRAMS, first(&folder.join("bin"), std::env::var_os(PROGRAMS).as_deref()))),
            None => eprintln!("linux-apps: there is no driver for Wine, so it uses X11"),
        }
    }
    if let Some(desktop) = desktop_for(program) {
        env.push(("XDG_CURRENT_DESKTOP", desktop.into()));
    }
    let e = bwos::unix::become_program(program, args, &env);
    Err(std::io::Error::new(e.kind(), format!("{program}: {e}")))
}

fn run() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--start") {
        return start(&args[1..]);
    }
    let starter = std::env::current_exe()?.to_str().ok_or(std::io::Error::other("its folder isn't UTF-8"))?.to_string();
    let terminal = match &args[..] {
        [] => vec![],
        [flag, command] if flag == "--terminal" => command.split_whitespace().map(String::from).collect(),
        _ => return Err(std::io::Error::other("usage: bw-linux-apps [--terminal COMMAND] or --start COMMAND...")),
    };
    let mut bus = Bus::connect()?;
    let apps = if Settings::load().xdg_apps { find(&terminal) } else { vec![] };
    let mut offer = |some: &[App], more: bool| {
        let list = some.iter().map(|a| {
            let start = [starter.as_str(), "--start"].into_iter();
            let command = start.chain(a.command.iter().map(String::as_str)).map(Value::from).collect();
            map([
                ("id", a.id.as_str().into()),
                ("name", a.name.as_str().into()),
                ("icon", a.icon.as_str().into()),
                ("command", Value::List(command)),
                ("opens-in", a.opens_in.as_str().into()),
                ("program", a.program.as_str().into()),
            ])
        });
        bus.call("systemb", "offer-apps", map([("apps", Value::List(list.collect())), ("more", more.into())]), &[])
    };
    offer(&[], false)?;
    for page in apps.chunks(PAGE) {
        if offer(page, true).is_err() {
            // One of them is bad. Don't lose the others.
            for app in page.chunks(1) {
                if let Err(e) = offer(app, true) {
                    eprintln!("linux-apps: {}: {e}", app[0].id);
                }
            }
        }
    }
    // Some may be on the desktop. There may be no shell.
    let _ = bus.call("shell", "apps-changed", map([]), &[]);
    bus.ready()
}

fn main() -> std::io::Result<()> {
    until_session_ends(run())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let c = |s| command(s, "My App").map(|w| w.join("|"));
        assert_eq!(c("app %U --x"), Some("app|--x".into()));
        assert_eq!(c(r#""/a b/c" "x\\"y" %c 100%%"#), Some("/a b/c|x\"y|My App|100%".into()));
        assert_eq!(c(r#"sh -c "echo \\$HOME""#), Some("sh|-c|echo $HOME".into()));
        assert_eq!((c("\"open"), c(""), c("%")), (None, None, None));
    }

    #[test]
    fn links_for_other_apps() {
        let app = |id: &str, exec: &str, types: &str| {
            let text =
                format!("[Desktop Entry]\nType=Application\nName=x\nTryExec=sh\nExec={exec}\nMimeType={types}\n");
            parse(id, &text, &[], &[]).unwrap()
        };
        let mut all = vec![
            app("steam", "/usr/bin/steam %U", "x-scheme-handler/steam;x-scheme-handler/steamlink;"),
            app("game", "steam steam://rungameid/1", ""),
            app("fox", "fox %u", "text/html;x-scheme-handler/http;x-scheme-handler/https;"),
            app("page", "fox --new-window https://example.org", ""),
            app("player", "player https://example.org", ""),
            app("other", "other C:/x steam:", ""),
            app("unknown", "steam nobody://x", ""),
            app("mail", "mail %u", "x-scheme-handler/mailto"),
        ];
        let found = |all: &[App], id: &str| {
            opens_in(all.iter().find(|a| a.id == id).unwrap(), all).unwrap_or_default().to_string()
        };
        let list: Vec<_> = all.iter().map(|a| found(&all, &a.id)).collect();
        assert_eq!(list, ["", "steam", "", "fox", "", "steam", "", ""]);
        // Steam twice: only the one with the same program is certain.
        all.push(app("com.steam", "flatpak run com.steam %U", "x-scheme-handler/steam;"));
        assert_eq!((found(&all, "game"), found(&all, "other")), ("steam".into(), "".into()));
    }

    #[test]
    fn desktops() {
        assert_eq!((desktop_for("/usr/bin/flameshot"), desktop_for("foot")), (Some("BlackWind:GNOME"), None));
    }

    #[test]
    fn front_ends_come_first() {
        let f = |others: Option<&str>| first(Path::new("/f"), others.map(OsStr::new));
        assert_eq!((f(None), f(Some("")), f(Some("/a:/b"))), ("/f".into(), "/f".into(), "/f:/a:/b".into()));
    }

    #[test]
    fn desktop_files() {
        let p = |more: &str, terminal: &[String]| {
            let text = format!("# c\n[Desktop Entry]\nType=Application\nName=Shell\nName[de]=Muschel\nExec=sh %f\n{more}\n[Desktop Action x]\nName=No\n");
            parse("a", &text, terminal, &["de_AT".into(), "de".into()])
        };
        let a = p("Icon=x", &[]).unwrap();
        assert_eq!((a.name.as_str(), a.icon.as_str(), &a.command[..]), ("Muschel", "x", &["sh".to_string()][..]));
        for hidden in [
            "NoDisplay=true",
            "Hidden=true",
            "OnlyShowIn=GNOME;",
            "NotShowIn=KDE;BlackWind;",
            "TryExec=/no/such",
            "Terminal=true",
            "Type=Link",
        ] {
            assert_eq!(p(hidden, &[]), None, "{hidden}");
        }
        assert_eq!(p("Terminal=true", &["foot".into(), "-e".into()]).unwrap().command, ["foot", "-e", "sh"]);
        assert!(p("OnlyShowIn=GNOME;BlackWind;", &[]).is_some());
        // The terminal isn't what makes it this app.
        let sh = std::fs::canonicalize(installed("sh").unwrap()).unwrap();
        assert_eq!(Path::new(&p("Terminal=true", &["foot".into()]).unwrap().program), sh);
        assert_eq!(own_program(&["sh".into(), "x".into()]), None);
    }
}
