// SPDX-License-Identifier: MIT
//! Apps ask the user for files (`org.freedesktop.portal.FileChooser`). `bw-files` shows the question. It knows nothing of
//! MIME types, so they become patterns for names here.
use crate::portal::address;
use bwbus::{map, Value};
use dbus_messages::{Any, Writer};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const INTERFACE: &str = "org.freedesktop.portal.FileChooser";
/// In the session file
pub const PROGRAM: &str = "files";
/// Kinds of a pattern
const PATTERN: i64 = 0;
const MIME: i64 = 1;
const MAX_FILTERS: usize = 64;
/// In all filters together, so that the question fits into a message.
const MAX_PATTERNS: usize = 1500;

/// What an answer needs of the question.
#[derive(Default)]
pub struct Files {
    kind: String,
    /// As the app has them, since it gets the chosen one back.
    filters: Vec<(String, Vec<(i64, String)>)>,
    /// The number of the one to begin with
    filter: usize,
    /// `SaveFiles` has names already, and needs a folder for them.
    names: Vec<String>,
    /// The beginning of the answer, if there is more to come
    paths: Vec<String>,
}

bw_abi::keep!(struct Files { kind, filters, filter, names, paths });

/// The text in bytes that end with a zero.
fn path(v: &Any) -> String {
    let Any::Bytes(b) = v else { return String::new() };
    let end = b.iter().position(|b| *b == 0).unwrap_or(b.len());
    String::from_utf8(b[..end].to_vec()).unwrap_or_default()
}

fn filter(v: &Any) -> Option<(String, Vec<(i64, String)>)> {
    let [name, patterns] = v.list() else { return None };
    let one = |p: &Any| match p.list() {
        [kind, text] => Some((kind.number()?, text.text().to_string())),
        _ => None,
    };
    Some((name.text().into(), patterns.list().iter().filter_map(one).collect()))
}

/// Which names have a type, from what is installed (shared-mime-info).
struct Types(Vec<(String, String)>);

impl Types {
    fn load() -> Types {
        let var = |n| std::env::var_os(n).filter(|v| !v.is_empty());
        let own = var("XDG_DATA_HOME").map(PathBuf::from);
        let own = own.or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")));
        let system = var("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
        let folders = own.into_iter().chain(std::env::split_paths(&system)).map(|d| d.join("mime"));
        let read = |f: PathBuf| {
            let read = |name| std::fs::read_to_string(f.join(name)).unwrap_or_default();
            (read("globs2"), read("subclasses"))
        };
        Types::parse(folders.map(read))
    }

    fn parse(files: impl Iterator<Item = (String, String)>) -> Types {
        let (mut all, mut parents) = (vec![], vec![]);
        for (globs, subclasses) in files {
            // Priority, type and pattern, and perhaps more.
            let glob = |l: &str| {
                let mut parts = l.split(':').skip(1);
                Some((parts.next()?.to_string(), parts.next().filter(|p| !p.is_empty())?.to_string()))
            };
            all.extend(globs.lines().filter(|l| !l.starts_with('#')).filter_map(glob));
            parents.extend(
                subclasses.lines().filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.to_string())),
            );
        }
        // What is also another type has the patterns of both. Most have one parent, and some of those another.
        for _ in 0..3 {
            let more: Vec<_> = parents
                .iter()
                .flat_map(|(kind, parent)| {
                    all.iter().filter(move |(t, _)| t == kind).map(move |(_, p)| (parent.clone(), p.clone()))
                })
                .collect();
            let known: BTreeSet<_> = all.iter().cloned().collect();
            all.extend(more.into_iter().filter(|m| !known.contains(m)).collect::<BTreeSet<_>>());
        }
        Types(all)
    }

    fn patterns(&self, kind: &str) -> Vec<String> {
        // Everything is made of bytes.
        if ["*/*", "*", "application/octet-stream"].contains(&kind) {
            return vec!["*".into()];
        }
        let fits = |t: &str| match kind.strip_suffix('*') {
            Some(start) if start.ends_with('/') => t.starts_with(start),
            _ => t == kind,
        };
        let mut all: Vec<String> = vec![];
        for (_, p) in self.0.iter().filter(|(t, _)| fits(t)) {
            if !all.contains(p) {
                all.push(p.clone());
            }
        }
        all
    }
}

impl Files {
    /// What this method asks for.
    pub fn read(member: &str, options: &Any) -> Files {
        let kind = match member {
            "SaveFile" => "save",
            "SaveFiles" => "folder",
            _ if options.get("directory").number() == Some(1) => "folder",
            _ => "open",
        };
        let mut filters: Vec<_> = options.get("filters").list().iter().take(MAX_FILTERS).filter_map(filter).collect();
        let current = filter(options.get("current_filter"));
        let at = current.as_ref().and_then(|c| filters.iter().position(|f| f == c));
        if let (Some(c), None) = (current, at) {
            // There is no choice then.
            filters = vec![c];
        }
        let name = |n: &Any| Some(Path::new(&path(n)).file_name()?.to_str()?.to_string());
        let names = options.get("files").list().iter().filter_map(name).collect();
        Files { kind: kind.into(), filters, filter: at.unwrap_or(0), names, paths: vec![] }
    }

    pub fn question(&self, title: &str, app: &str, options: &Any) -> Value {
        let needs_types = self.filters.iter().any(|f| f.1.iter().any(|p| p.0 == MIME));
        let types = if needs_types { Types::load() } else { Types(vec![]) };
        let mut left = MAX_PATTERNS;
        let filters = self.filters.iter().map(|(name, patterns)| {
            let mut all = vec![];
            for (kind, text) in patterns {
                match *kind {
                    PATTERN => all.push(text.clone()),
                    MIME => all.extend(types.patterns(text)),
                    _ => {}
                }
            }
            // The user must find their files even if the type is unknown here.
            if all.is_empty() || all.len() > left {
                all = vec!["*".into()];
            }
            left = left.saturating_sub(all.len());
            let patterns = all.iter().map(|p| p.as_str().into()).collect();
            map([("name", name.as_str().into()), ("patterns", Value::List(patterns))])
        });
        let choices = options.get("choices").list().iter().filter_map(|c| {
            let [id, label, all, chosen] = c.list() else { return None };
            let one = |c: &Any| match c.list() {
                [id, label] => Some(map([("id", id.text().into()), ("label", label.text().into())])),
                _ => None,
            };
            let all: Vec<Value> = all.list().iter().filter_map(one).collect();
            let first = all.first().and_then(|c| c.get("id")).and_then(Value::str).unwrap_or("false").to_string();
            let chosen = if chosen.text().is_empty() { &first } else { chosen.text() };
            Some(map([
                ("id", id.text().into()),
                ("label", label.text().into()),
                ("choices", Value::List(all.clone())),
                ("chosen", chosen.into()),
            ]))
        });
        // An existing file to save to says both.
        let file = path(options.get("current_file"));
        let (above, file) = match (Path::new(&file).parent(), Path::new(&file).file_name()) {
            (Some(above), Some(name)) => (above.to_string_lossy().into_owned(), name.to_string_lossy().into_owned()),
            _ => Default::default(),
        };
        let or = |a: String, b: String| if a.is_empty() { b } else { a };
        let folder = or(path(options.get("current_folder")), above);
        let name = or(options.get("current_name").text().into(), file);
        let accept: String = options.get("accept_label").text().chars().filter(|c| *c != '_').collect();
        map([
            ("kind", self.kind.as_str().into()),
            ("title", title.into()),
            ("app", app.into()),
            ("accept", accept.as_str().into()),
            ("folder", folder.as_str().into()),
            ("name", name.as_str().into()),
            ("many", (options.get("multiple").number() == Some(1)).into()),
            ("filters", Value::List(filters.collect())),
            ("filter", (self.filter as i64).into()),
            ("options", Value::List(choices.collect())),
        ])
    }

    /// Names in this folder that aren't taken.
    fn free_names(&self, folder: &str) -> Vec<String> {
        let mut all: Vec<PathBuf> = vec![];
        for name in &self.names {
            let (stem, ending) = match name.rfind('.').filter(|at| *at > 0) {
                Some(at) => name.split_at(at),
                None => (&name[..], ""),
            };
            let try_it = |n: u32| match n {
                0 => Path::new(folder).join(name),
                n => Path::new(folder).join(format!("{stem} ({n}){ending}")),
            };
            let is_free = |p: &PathBuf| !all.contains(p) && p.symlink_metadata().is_err();
            all.extend((0..10_000).map(try_it).find(is_free));
        }
        all.into_iter().filter_map(|p| p.into_os_string().into_string().ok()).collect()
    }

    /// Another part of the answer. Returns whether that was all.
    pub fn hear(&mut self, answer: &Value) -> bool {
        let paths = answer.get("paths").and_then(Value::list).unwrap_or_default();
        self.paths.extend(paths.iter().filter_map(|p| p.str().map(String::from)));
        answer.get("more").and_then(Value::bool) != Some(true)
    }

    /// The end of the request: how it went, and what the user chose.
    pub fn response(&self, answer: &Value) -> Vec<u8> {
        let mut paths = self.paths.clone();
        if let ([folder], false) = (&paths[..], self.names.is_empty()) {
            paths = self.free_names(folder);
        }
        // 1: the user said no.
        let w = Writer::default().u32(paths.is_empty() as u32);
        if paths.is_empty() {
            return w.array('{', |w| w).done();
        }
        let addresses: Vec<String> = paths.iter().map(|p| address(p)).collect();
        let at = answer.get("filter").and_then(Value::int).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        w.array('{', |w| {
            let mut w = w.entry("uris", "as").strings(addresses.iter().map(|a| &**a));
            if self.kind == "open" {
                w = w.entry("writable", "b").u32(1);
            }
            if let Some((name, patterns)) = self.filters.get(at) {
                w = w.entry("current_filter", "(sa(us))").structure().string(name);
                w = w.array('(', |w| patterns.iter().fold(w, |w, (kind, p)| w.structure().u32(*kind as u32).string(p)));
            }
            if let Some(Value::Map(options)) = answer.get("options") {
                w = w.entry("choices", "a(ss)").array('(', |w| {
                    options.iter().fold(w, |w, (id, v)| w.structure().string(id).string(v.str().unwrap_or_default()))
                });
            }
            w
        })
        .done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        let globs = "# comment\n50:image/png:*.png\n50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:text/plain:*.txt\n\
            50:text/x-csrc:*.c:cs\n50:text/x-c++src:*.cc\n";
        let subclasses = "text/x-csrc text/plain\ntext/x-c++src text/x-csrc\n";
        let types = Types::parse([(globs.to_string(), subclasses.to_string())].into_iter());
        assert_eq!(types.patterns("image/*"), ["*.png", "*.jpg", "*.jpeg"]);
        assert_eq!(types.patterns("text/plain"), ["*.txt", "*.c", "*.cc"]);
        assert_eq!(types.patterns("application/octet-stream"), ["*"]);
        assert!(types.patterns("application/x-unknown").is_empty());
    }

    #[test]
    fn free() {
        let files = Files { names: ["a.txt", "a.txt", "b"].map(String::from).to_vec(), ..Default::default() };
        assert_eq!(files.free_names("/nowhere"), ["/nowhere/a.txt", "/nowhere/a (1).txt", "/nowhere/b"]);
    }
}
