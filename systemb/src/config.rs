// SPDX-License-Identifier: MIT
//! Session files. YAML here, the registry on NT later, so only shapes that both
//! can hold are allowed: strings, integers, booleans, lists of non-empty
//! strings, and maps whose names don't differ only by case.
use bwbus::{Value, SYSTEMB};
use std::collections::{BTreeMap, BTreeSet};
use yaml_rust2::{Yaml, YamlLoader};

/// Name used by the tool holding the debug channel.
pub const DEBUGGER: &str = "debugger";
const GRANTS: [&str; 11] =
    ["layer", "screen", "shell", "apps", "lock", "screenshot", "history", "awake", "shortcuts", "permissions", "debug"];

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub run: String,
    pub args: Vec<String>,
    /// Added to systemb's own environment.
    pub env: BTreeMap<String, String>,
    /// Start once all of these are ready.
    pub after: Vec<String>,
    pub grants: Vec<String>,
    /// The session ends when this program does.
    pub essential: bool,
    /// Start again if it fails.
    pub restart: bool,
    /// Not started with the session, but from the launcher under this name.
    pub launcher: Option<String>,
}

type Result<T> = std::result::Result<T, String>;

pub fn parse(text: &str) -> Result<BTreeMap<String, Program>> {
    let docs = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
    let [doc] = &docs[..] else { return Err("expected one document".into()) };
    let mut root = entries(convert(doc, "session")?, "session")?;
    match root.remove("version") {
        Some(Value::Int(1)) => {}
        _ => return Err("session: version must be 1".into()),
    }
    let list = entries(root.remove("programs").ok_or("session: programs is missing")?, "programs")?;
    no_more(root, "session")?;
    let mut programs = BTreeMap::new();
    for (name, v) in list {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(format!("{name}: names use a-z, 0-9 and -"));
        }
        if name == SYSTEMB || name == DEBUGGER {
            return Err(format!("{name}: this name is reserved"));
        }
        let mut m = entries(v, &name)?;
        let run = match m.remove("run") {
            Some(Value::Str(s)) if !s.is_empty() => s,
            _ => return Err(format!("{name}: run must name a program")),
        };
        let launcher = match m.remove("launcher") {
            None => None,
            Some(Value::Str(s)) if !s.is_empty() => Some(s),
            _ => return Err(format!("{name}: launcher must be the name to show")),
        };
        let mut env = BTreeMap::new();
        for (k, v) in m.remove("env").map_or(Ok(BTreeMap::new()), |v| entries(v, &format!("{name}: env")))? {
            let Value::Str(v) = v else { return Err(format!("{name}: env: {k} must be text; quote numbers")) };
            if k.is_empty() || k.contains(['=', '\0']) || k.starts_with("BW_") || v.contains('\0') {
                return Err(format!("{name}: env: {k} can't be set"));
            }
            env.insert(k, v);
        }
        let mut list = |key: &str| match m.remove(key) {
            None => Ok(vec![]),
            Some(Value::List(l)) => Ok(l.iter().filter_map(|v| v.str().map(String::from)).collect()),
            _ => Err(format!("{name}: {key} must be a list of strings")),
        };
        let (args, after, grants) = (list("args")?, list("after")?, list("grants")?);
        let mut flag = |key: &str| match m.remove(key) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(b),
            _ => Err(format!("{name}: {key} must be true or false")),
        };
        let (essential, restart) = (flag("essential")?, flag("restart")?);
        no_more(m, &name)?;
        if let Some(g) = grants.iter().find(|g| !GRANTS.contains(&g.as_str())) {
            return Err(format!("{name}: unknown grant {g}"));
        }
        programs.insert(name, Program { run, args, env, after, grants, essential, restart, launcher });
    }
    check_order(&programs)?;
    Ok(programs)
}

fn check_order(programs: &BTreeMap<String, Program>) -> Result<()> {
    for (name, p) in programs {
        if let Some(a) = p.after.iter().find(|a| !programs.contains_key(*a)) {
            return Err(format!("{name}: waits for unknown program {a}"));
        }
        if let Some(a) = p.after.iter().find(|a| programs[*a].launcher.is_some()) {
            return Err(format!("{name}: waits for {a}, which only starts from the launcher"));
        }
    }
    let mut started = BTreeSet::new();
    while started.len() < programs.len() {
        let next: Vec<_> = programs
            .iter()
            .filter(|(n, p)| !started.contains(*n) && p.after.iter().all(|a| started.contains(a)))
            .collect();
        if next.is_empty() {
            let stuck: Vec<_> = programs.keys().filter(|n| !started.contains(*n)).map(String::as_str).collect();
            return Err(format!("programs wait for each other: {}", stuck.join(", ")));
        }
        started.extend(next.into_iter().map(|(n, _)| n));
    }
    Ok(())
}

fn entries(v: Value, what: &str) -> Result<BTreeMap<String, Value>> {
    if let Value::Map(m) = v {
        Ok(m)
    } else {
        Err(format!("{what}: expected named entries"))
    }
}

fn no_more(m: BTreeMap<String, Value>, what: &str) -> Result<()> {
    m.keys().next().map_or(Ok(()), |k| Err(format!("{what}: unknown setting {k}")))
}

fn convert(y: &Yaml, what: &str) -> Result<Value> {
    Ok(match y {
        Yaml::Boolean(b) => Value::Bool(*b),
        Yaml::Integer(i) => Value::Int(*i),
        Yaml::String(s) => Value::Str(s.clone()),
        Yaml::Array(items) => Value::List(
            items
                .iter()
                .map(|i| match i {
                    Yaml::String(s) if !s.is_empty() => Ok(Value::Str(s.clone())),
                    _ => Err(format!("{what}: lists may only hold non-empty strings; quote numbers")),
                })
                .collect::<Result<_>>()?,
        ),
        Yaml::Hash(h) => {
            let mut m = BTreeMap::new();
            let mut seen = BTreeSet::new();
            for (k, v) in h {
                let k = k.as_str().ok_or_else(|| format!("{what}: names must be strings"))?;
                if !seen.insert(k.to_lowercase()) {
                    return Err(format!("{what}: {k} appears twice, ignoring case"));
                }
                m.insert(k.to_string(), convert(v, k)?);
            }
            Value::Map(m)
        }
        _ => return Err(format!("{what}: only text, whole numbers, true/false, lists and maps are allowed")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(programs: &str) -> String {
        parse(&format!("version: 1\nprograms:\n{programs}")).unwrap_err()
    }

    #[test]
    fn reads_a_session() {
        let p = parse("version: 1\nprograms:\n  a: {run: x, args: [no, '1'], env: {HOME: /x}, essential: true}\n  b: {run: y, after: [a], grants: [layer]}").unwrap();
        // YAML 1.2: `no` is text, not false.
        assert_eq!(p["a"].args, ["no", "1"]);
        assert_eq!(p["a"].env["HOME"], "/x");
        assert!(p["a"].essential && !p["a"].restart);
        assert_eq!((&p["b"].after[..], &p["b"].grants[..]), (&["a".to_string()][..], &["layer".to_string()][..]));
    }

    #[test]
    fn refuses_what_the_registry_cannot_hold() {
        assert!(error("  a: {run: x, args: ['']}").contains("non-empty"));
        assert!(error("  a: {run: x, args: [1]}").contains("quote numbers"));
        assert!(error("  a: {run: x, Run: y}").contains("ignoring case"));
        assert!(error("  a: {run: 1.5}").contains("allowed"));
        assert!(error("  a: {run: ~}").contains("allowed"));
    }

    #[test]
    fn refuses_mistakes() {
        assert!(error("  a: {run: x, grnats: [layer]}").contains("unknown setting grnats"));
        assert!(error("  a: {run: x, env: {A: 1}}").contains("must be text"));
        assert!(error("  a: {run: x, env: {BW_NAME: b}}").contains("can't be set"));
        assert!(error("  a: {run: x, grants: [root]}").contains("unknown grant root"));
        assert!(error("  a: {run: x, after: [b]}").contains("unknown program b"));
        assert!(error("  a: {run: x, after: [b]}\n  b: {run: x, after: [a]}").contains("wait for each other: a, b"));
        assert!(error("  a: {run: x, launcher: ''}").contains("name to show"));
        assert!(error("  a: {run: x, after: [b]}\n  b: {run: x, launcher: B}").contains("only starts from"));
        assert!(error("  systemb: {run: x}").contains("reserved"));
        assert!(error("  A: {run: x}").contains("names use"));
        assert!(parse("version: 2\nprograms: {}").is_err());
    }
}
