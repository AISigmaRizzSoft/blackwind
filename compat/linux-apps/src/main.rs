// SPDX-License-Identifier: MIT
//! Offers installed Linux apps to systemb, so that the launcher shows them.
//!
//!     bw-linux-apps [--terminal COMMAND]
//!
//! This is the only part of BlackWind that knows about `.desktop` files and
//! icon themes. It needs the `apps` grant, runs once and exits. Apps get the
//! environment that the session file sets for this program, so that is the place
//! for `WAYLAND_DISPLAY`. Apps for the terminal are only offered with
//! `--terminal`, which is put in front of their command.
use bwbus::{map, until_session_ends, Bus, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const PAGE: usize = 50;

#[derive(Debug, PartialEq)]
struct App {
    id: String,
    name: String,
    icon: String,
    command: Vec<String>,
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
fn installed(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|p| p.join(program).is_file())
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
    if !installed(needed) {
        return None;
    }
    if yes("Terminal") {
        if terminal.is_empty() {
            return None;
        }
        command = [terminal, &command].concat();
    }
    Some(App { id: id.into(), name, icon: e.get("Icon").copied().unwrap_or_default().into(), command })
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
    apps.iter()
        .filter_map(|(id, path)| parse(id, &std::fs::read_to_string(path).ok()?, terminal, &languages))
        .map(|a| App { icon: find_icon(&a.icon, &data), ..a })
        .collect()
}

fn run() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let terminal = match &args[..] {
        [] => vec![],
        [flag, command] if flag == "--terminal" => command.split_whitespace().map(String::from).collect(),
        _ => return Err(std::io::Error::other("usage: bw-linux-apps [--terminal COMMAND]")),
    };
    let mut bus = Bus::connect()?;
    let apps = find(&terminal);
    let mut offer = |some: &[App], more: bool| {
        let list = some.iter().map(|a| {
            let command = a.command.iter().map(|w| w.as_str().into()).collect();
            map([
                ("id", a.id.as_str().into()),
                ("name", a.name.as_str().into()),
                ("icon", a.icon.as_str().into()),
                ("command", Value::List(command)),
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
    }
}
