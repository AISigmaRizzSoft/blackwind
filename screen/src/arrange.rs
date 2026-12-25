// SPDX-License-Identifier: MIT
//! Where the user's monitors are, next to and above each other.
//!
//! Kept in `blackwind/monitors.yaml` in the configuration folder, by name and from
//! left to right:
//!
//! ```yaml
//! - { name: "DP-1", row: 0, main: false, on: true }
//! - { name: "HDMI-A-1", row: 0, main: true, on: true }
//! ```
//!
//! Rows go from top to bottom, and each is in the middle of the others. So no
//! monitor can be out of the pointer's reach, whichever are connected.
use bwbus::{map, Value};
use bwwm::monitors::are_possible;
use bwwm::{Area, MAX_SIZE};
use std::io::{Error, Result};
use std::path::PathBuf;
use yaml_rust2::YamlLoader;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub row: i64,
    /// Panels and new things go here.
    pub main: bool,
    pub on: bool,
}

/// From left to right. Also has monitors that aren't connected now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrangement(pub Vec<Entry>);

/// A monitor's name and size.
pub type Real<'a> = (&'a str, (u32, u32));

fn file() -> Option<PathBuf> {
    let var = |n| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?.join("blackwind/monitors.yaml"))
}

/// Something for the desktop to know a monitor by.
pub fn id_of(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

impl Arrangement {
    pub fn load() -> Arrangement {
        parse(&file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
    }

    pub fn save(&self) -> Result<()> {
        let file = file().ok_or_else(|| Error::other("there is no configuration folder"))?;
        std::fs::create_dir_all(file.parent().unwrap())?;
        // Replaced in one step, so nobody reads half a file.
        let new = file.with_extension(format!("yaml.{}", std::process::id()));
        std::fs::write(&new, self.write())?;
        std::fs::rename(&new, file)
    }

    fn write(&self) -> String {
        let line = |Entry { name, row, main, on }: &Entry| {
            format!("- {{ name: \"{name}\", row: {row}, main: {main}, on: {on} }}\n")
        };
        self.0.iter().map(line).collect()
    }

    /// The same with these too. New ones go to the right of the rest.
    fn with<'a>(&self, names: impl Iterator<Item = &'a str>) -> Arrangement {
        let mut all = self.0.clone();
        for name in names {
            if !all.iter().any(|e| e.name == name) {
                // Where most of them are.
                let rows = |row: i64| self.0.iter().filter(|e| e.row == row).count();
                let row = self.0.iter().map(|e| e.row).max_by_key(|r| (rows(*r), -r)).unwrap_or(0);
                all.push(Entry { name: name.into(), row, main: false, on: true });
            }
        }
        Arrangement(all)
    }

    /// Names of those that are turned off.
    pub fn off(&self) -> Vec<String> {
        self.0.iter().filter(|e| !e.on).map(|e| e.name.clone()).collect()
    }

    /// Where these are, with the main one first. The first number is which one it is.
    pub fn place(&self, monitors: &[Real]) -> Vec<(usize, Area)> {
        let all = self.with(monitors.iter().map(|m| m.0));
        // From left to right, those that are there.
        let there: Vec<(&Entry, usize)> =
            all.0.iter().filter_map(|e| Some((e, monitors.iter().position(|m| m.0 == e.name)?))).collect();
        let size = |i: usize| (monitors[i].1 .0.clamp(1, MAX_SIZE), monitors[i].1 .1.clamp(1, MAX_SIZE));
        let mut rows: Vec<i64> = there.iter().map(|(e, _)| e.row).collect();
        rows.sort();
        rows.dedup();
        let in_row = |row: i64| there.iter().filter(move |(e, _)| e.row == row).map(|(_, i)| *i);
        let width = |row: i64| in_row(row).map(|i| size(i).0).sum::<u32>();
        let widest = rows.iter().map(|r| width(*r)).max().unwrap_or(0);
        let mut placed = vec![];
        let mut top = 0;
        for row in rows {
            let mut left = (widest - width(row)) / 2;
            let height = in_row(row).map(|i| size(i).1).max().unwrap_or(0);
            for i in in_row(row) {
                let (w, h) = size(i);
                let mut area = Area { x: left, y: top + (height - h) / 2, w, h };
                if !are_possible(&[area]) {
                    // Too far away. It shows the same as another one.
                    (area.x, area.y) = (0, 0);
                }
                placed.push((i, area));
                left += w;
            }
            top += height;
        }
        let main = there.iter().find(|(e, _)| e.main).or(there.first()).map(|(_, i)| *i);
        placed.sort_by_key(|(i, _)| Some(*i) != main);
        placed
    }

    /// The answer to `monitors`, for those that are connected.
    pub fn list(&self, monitors: &[Real]) -> Value {
        let all = self.with(monitors.iter().map(|m| m.0));
        let on: Vec<Real> = monitors.iter().filter(|m| all.0.iter().any(|e| e.on && e.name == m.0)).copied().collect();
        // If none would be, all of them are.
        let on = if on.is_empty() { monitors.to_vec() } else { on };
        let main = all.place(&on).first().map(|(i, _)| on[*i].0);
        let one = |e: &Entry| {
            let (name, (w, h)) = monitors.iter().find(|m| m.0 == e.name)?;
            Some(map([
                ("name", (*name).into()),
                ("width", (*w as i64).into()),
                ("height", (*h as i64).into()),
                ("row", e.row.into()),
                ("main", (main == Some(name)).into()),
                ("on", on.iter().any(|m| m.0 == *name).into()),
            ]))
        };
        Value::List(all.0.iter().filter_map(one).collect())
    }

    /// Do what `arrange` says. Those that it doesn't mention stay between the same ones.
    pub fn change(&self, body: &Value) -> std::result::Result<Arrangement, String> {
        let list = body.get("monitors").and_then(Value::list).ok_or("monitors must be a list")?;
        let mut new: Vec<Entry> = vec![];
        for m in list {
            let name = m.get("name").and_then(Value::str).ok_or("name must be text")?;
            // This is all that kernels use.
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return Err(format!("{name} isn't the name of a monitor"));
            }
            if new.iter().any(|e| e.name == name) {
                return Err(format!("{name} is there twice"));
            }
            let flag = |key: &str| m.get(key).and_then(Value::bool).ok_or(format!("{key} must be true or false"));
            let row = m.get("row").and_then(Value::int).filter(|r| (-99..=99).contains(r));
            let row = row.ok_or("row must be a small number")?;
            new.push(Entry { name: name.into(), row, main: flag("main")?, on: flag("on")? });
        }
        let mut all = self.with(new.iter().map(|e| e.name.as_str())).0;
        let is_new = |e: &Entry| new.iter().any(|n| n.name == e.name);
        let places: Vec<usize> = (0..all.len()).filter(|i| is_new(&all[*i])).collect();
        if new.iter().any(|e| e.main) {
            all.iter_mut().for_each(|e| e.main = false);
        }
        places.into_iter().zip(new).for_each(|(i, e)| all[i] = e);
        Ok(Arrangement(all))
    }
}

/// Wrong entries are ignored.
fn parse(text: &str) -> Arrangement {
    let docs = YamlLoader::load_from_str(text).unwrap_or_default();
    let list = docs.first().and_then(|y| y.as_vec().cloned()).unwrap_or_default();
    let mut all: Vec<Entry> = vec![];
    for y in list {
        let Some(name) = y["name"].as_str().filter(|n| !all.iter().any(|e| e.name == *n)) else { continue };
        all.push(Entry {
            name: name.into(),
            row: y["row"].as_i64().unwrap_or(0).clamp(-99, 99),
            main: y["main"].as_bool().unwrap_or(false),
            on: y["on"].as_bool().unwrap_or(true),
        });
    }
    Arrangement(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Real = ("A", (1920, 1080));
    const B: Real = ("B", (2560, 1440));
    const C: Real = ("C", (800, 600));

    fn area(x: u32, y: u32, (w, h): (u32, u32)) -> Area {
        Area { x, y, w, h }
    }

    fn arrange(list: &[(&str, i64, bool, bool)]) -> Arrangement {
        let one = |&(name, row, main, on): &(&str, i64, bool, bool)| Entry { name: name.into(), row, main, on };
        Arrangement(list.iter().map(one).collect())
    }

    #[test]
    fn next_to_each_other() {
        let none = Arrangement::default();
        assert_eq!(none.place(&[]), []);
        assert_eq!(none.place(&[A, B]), [(0, area(0, 180, A.1)), (1, area(1920, 0, B.1))]);
        // The main one is on the right, and still the first.
        let right = arrange(&[("B", 0, false, true), ("A", 0, true, true)]);
        assert_eq!(right.place(&[A, B]), [(0, area(2560, 180, A.1)), (1, area(0, 0, B.1))]);
        // No hole without the other one, and a new one is at the end.
        assert_eq!(right.place(&[A, C]), [(0, area(0, 0, A.1)), (1, area(1920, 240, C.1))]);
        assert_eq!(right.place(&[C]), [(0, area(0, 0, C.1))]);
    }

    #[test]
    fn above_each_other() {
        let all = arrange(&[("A", 1, true, true), ("C", -1, false, true)]);
        assert_eq!(all.place(&[A, C]), [(0, area(0, 600, A.1)), (1, area(560, 0, C.1))]);
    }

    #[test]
    fn too_many() {
        let names: Vec<String> = (0..16).map(|i| format!("M{i}")).collect();
        let all: Vec<Real> = names.iter().map(|n| (n.as_str(), (4096, 9000))).collect();
        let areas: Vec<Area> = Arrangement::default().place(&all).into_iter().map(|p| p.1).collect();
        assert!(areas.len() == 16 && are_possible(&areas));
    }

    #[test]
    fn files() {
        let all = arrange(&[("HDMI-A-1", 0, false, true), ("DP-1", -1, true, false)]);
        assert_eq!(parse(&all.write()), all);
        assert_eq!(all.off(), ["DP-1"]);
        assert_eq!(parse("- 5\n- {name: A}\n- {name: A, row: 3}\n- {row: 1}"), arrange(&[("A", 0, false, true)]));
        assert_eq!(parse(": ["), Arrangement::default());
    }

    #[test]
    fn changes() {
        let entry = |name: &str, row: i64, main: bool, on: bool| {
            map([("name", name.into()), ("row", row.into()), ("main", main.into()), ("on", on.into())])
        };
        let body = |list: Vec<Value>| map([("monitors", Value::List(list))]);
        let old = arrange(&[("A", 0, true, true), ("gone", 0, false, true), ("B", 0, false, true)]);
        let new = old.change(&body(vec![entry("B", 0, true, true), entry("A", 1, false, false)])).unwrap();
        assert_eq!(new, arrange(&[("B", 0, true, true), ("gone", 0, false, true), ("A", 1, false, false)]));
        for bad in [
            map([]),
            body(vec![map([])]),
            body(vec![entry("a\"b", 0, true, true)]),
            body(vec![entry("A", 1000, true, true)]),
            body(vec![entry("A", 0, true, true), entry("A", 0, true, true)]),
        ] {
            assert!(old.change(&bad).is_err());
        }
        // What the user sees of it: none can't be on, and one is the main one.
        let all = arrange(&[("A", 0, false, false), ("B", 0, false, false)]);
        let list = all.list(&[B, A]);
        let list = list.list().unwrap();
        let count = |key: &str| list.iter().filter(|v| v.get(key).and_then(Value::bool) == Some(true)).count();
        assert_eq!(list.iter().map(|v| v.get("name").unwrap().str().unwrap()).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!((count("on"), count("main")), (2, 1));
    }
}
