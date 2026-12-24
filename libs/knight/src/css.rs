// SPDX-License-Identifier: MIT
//! Reading CSS: tokens, rules and selectors. What properties mean is in
//! `style`.
//!
//! As in browsers, a mistake costs the rule or declaration it is in and
//! nothing else. Mistakes are collected with their line, for theme authors.
use std::fmt;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Ident(String),
    /// `@name`
    At(String),
    /// `#name`
    Hash(String),
    Str(String),
    /// Number and unit. The unit is empty or `%` or a name.
    Number(f32, String),
    /// `name(`, up to the matching `)`.
    Function(String, Vec<Token>),
    Space,
    Char(char),
}

/// How deep parentheses may be nested. Limits recursion.
const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub line: u32,
    pub text: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.text)
    }
}

/// States a node can be in, for selectors such as `:hover`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct States(pub u16);

impl States {
    pub const HOVER: States = States(1);
    pub const ACTIVE: States = States(2);
    pub const FOCUS: States = States(4);
    pub const FOCUS_VISIBLE: States = States(8);
    pub const FOCUS_WITHIN: States = States(16);
    pub const DISABLED: States = States(32);
    pub const CHECKED: States = States(64);
    pub const BACKDROP: States = States(128);
    pub const INDETERMINATE: States = States(256);
    /// Something that is being dragged could be dropped here.
    pub const DROP: States = States(512);

    fn named(name: &str) -> Option<States> {
        Some(match name {
            "hover" => States::HOVER,
            "active" => States::ACTIVE,
            "focus" => States::FOCUS,
            "focus-visible" => States::FOCUS_VISIBLE,
            "focus-within" => States::FOCUS_WITHIN,
            "disabled" => States::DISABLED,
            "checked" | "selected" => States::CHECKED,
            "backdrop" => States::BACKDROP,
            "indeterminate" => States::INDETERMINATE,
            _ => return None,
        })
    }

    pub fn set(&mut self, state: States, on: bool) {
        self.0 = if on { self.0 | state.0 } else { self.0 & !state.0 };
    }

    pub fn has(self, state: States) -> bool {
        self.0 & state.0 == state.0
    }
}

/// What selectors look at. The node itself comes last in a path, its
/// ancestors before it.
pub struct Element<'a> {
    pub name: &'a str,
    pub id: &'a str,
    pub classes: &'a [String],
    pub states: States,
    /// Position among its siblings, and how many there are.
    pub index: usize,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Test {
    Name(String),
    Id(String),
    Class(String),
    State(States),
    First,
    Last,
    /// The root, also called `window`.
    Root,
    Not(Vec<Test>),
}

impl Test {
    fn matches(&self, path: &[Element]) -> bool {
        let Some((e, above)) = path.split_last() else { return false };
        match self {
            Test::Name(n) => e.name == n,
            Test::Id(i) => e.id == i,
            Test::Class(c) => e.classes.contains(c),
            Test::State(s) => e.states.has(*s),
            Test::First => e.index == 0,
            Test::Last => e.index + 1 == e.count,
            Test::Root => above.is_empty(),
            Test::Not(tests) => !tests.iter().all(|t| t.matches(path)),
        }
    }

    fn weight(&self) -> u32 {
        match self {
            Test::Name(_) => 1,
            Test::Id(_) => 1 << 16,
            Test::Not(tests) => tests.iter().map(Test::weight).sum(),
            _ => 1 << 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    /// From the outermost to the node itself. True means the part must match
    /// the direct parent of the next one, not just any ancestor.
    parts: Vec<(Vec<Test>, bool)>,
    pub weight: u32,
}

impl Selector {
    pub fn matches(&self, path: &[Element]) -> bool {
        fn go(parts: &[(Vec<Test>, bool)], path: &[Element]) -> bool {
            let Some(((tests, _), above)) = parts.split_last() else { return true };
            if path.is_empty() || !tests.iter().all(|t| t.matches(path)) {
                return false;
            }
            let path = &path[..path.len() - 1];
            match above.last() {
                None => true,
                Some((_, true)) => go(above, path),
                // If this fails for the nearest match it may work further up,
                // because of direct parents.
                Some(_) => (1..=path.len()).rev().any(|n| go(above, &path[..n])),
            }
        }
        go(&self.parts, path)
    }
}

#[derive(Debug, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: Vec<Token>,
    pub important: bool,
    pub line: u32,
}

#[derive(Debug)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Rc<Vec<Declaration>>,
}

#[derive(Debug, Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    /// `@define-color`, as GTK themes use it.
    pub colors: Vec<(String, Vec<Token>)>,
    pub problems: Vec<Problem>,
}

struct Reader<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    line: u32,
}

fn starts_name(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '-' || c == '\\' || !c.is_ascii()
}

impl Reader<'_> {
    fn next(&mut self) -> Option<char> {
        let c = self.rest.next();
        self.line += (c == Some('\n')) as u32;
        c
    }

    fn name(&mut self, mut name: String) -> String {
        while let Some(&c) = self.rest.peek() {
            if !starts_name(c) && !c.is_ascii_digit() {
                break;
            }
            self.next();
            // An escaped character stands for itself.
            name.extend(if c == '\\' { self.next() } else { Some(c) });
        }
        name
    }

    /// The next token, with functions still open.
    fn token(&mut self) -> Option<Token> {
        let c = self.next()?;
        let peek = self.rest.peek().copied();
        Some(match c {
            '/' if peek == Some('*') => {
                self.next();
                let mut last = ' ';
                while let Some(c) = self.next() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                Token::Space
            }
            _ if c.is_whitespace() => Token::Space,
            '"' | '\'' => {
                let mut s = String::new();
                while let Some(d) = self.next() {
                    match d {
                        '\\' => s.extend(self.next()),
                        _ if d == c => break,
                        _ => s.push(d),
                    }
                }
                Token::Str(s)
            }
            '#' if peek.is_some_and(|p| starts_name(p) || p.is_ascii_digit()) => Token::Hash(self.name(String::new())),
            '@' if peek.is_some_and(starts_name) => Token::At(self.name(String::new())),
            _ if c.is_ascii_digit()
                || (c == '.' && peek.is_some_and(|p| p.is_ascii_digit()))
                || (matches!(c, '-' | '+') && peek.is_some_and(|p| p.is_ascii_digit() || p == '.')) =>
            {
                let mut n = String::from(c);
                while let Some(&d) = self.rest.peek().filter(|d| d.is_ascii_digit() || **d == '.' && !n.contains('.')) {
                    n.push(d);
                    self.next();
                }
                let unit = match self.rest.peek() {
                    Some('%') => {
                        self.next();
                        "%".into()
                    }
                    Some(u) if starts_name(*u) && *u != '-' => self.name(String::new()).to_ascii_lowercase(),
                    _ => String::new(),
                };
                let Ok(n) = n.parse::<f32>() else { return Some(Token::Char(c)) };
                Token::Number(n.clamp(-1e6, 1e6), unit)
            }
            _ if starts_name(c) => {
                let first = if c == '\\' { self.next().unwrap_or(' ') } else { c };
                Token::Ident(self.name(first.into()))
            }
            _ => Token::Char(c),
        })
    }

    /// The arguments of a function, up to its closing parenthesis.
    fn arguments(&mut self, depth: usize) -> Vec<Token> {
        let mut list = vec![];
        while let Some(t) = self.token() {
            match t {
                Token::Char(')') => break,
                t => self.push(&mut list, t, depth),
            }
        }
        list
    }

    fn push(&mut self, list: &mut Vec<Token>, t: Token, depth: usize) {
        match (list.last(), t) {
            (Some(Token::Ident(_)), Token::Char('(')) if depth < MAX_DEPTH => {
                let Some(Token::Ident(name)) = list.pop() else { unreachable!() };
                let arguments = self.arguments(depth + 1);
                list.push(Token::Function(name.to_ascii_lowercase(), arguments));
            }
            (None | Some(Token::Space), Token::Space) => {}
            // Only inside of others, as in calc(2 * (1px + 1em)).
            (_, Token::Char('(')) if depth > 0 && depth < MAX_DEPTH => {
                let arguments = self.arguments(depth + 1);
                list.push(Token::Function(String::new(), arguments));
            }
            (_, t) => list.push(t),
        }
    }

    /// Everything up to one of the given characters, which is returned too.
    fn until(&mut self, ends: &[char]) -> (Vec<Token>, Option<char>) {
        let mut list = vec![];
        let end = loop {
            match self.token() {
                Some(Token::Char(c)) if ends.contains(&c) => break Some(c),
                Some(t) => self.push(&mut list, t, 0),
                None => break None,
            }
        };
        while list.last() == Some(&Token::Space) {
            list.pop();
        }
        (list, end)
    }

    /// Skip a block whose opening brace was just read.
    fn skip_block(&mut self) {
        let mut depth = 1;
        while depth > 0 {
            match self.token() {
                Some(Token::Char('{')) => depth += 1,
                Some(Token::Char('}')) => depth -= 1,
                Some(_) => {}
                None => return,
            }
        }
    }
}

/// Split at a character, outside of functions.
pub fn split(tokens: &[Token], at: char) -> impl Iterator<Item = &[Token]> {
    tokens.split(move |t| *t == Token::Char(at)).map(trim)
}

pub fn trim(mut t: &[Token]) -> &[Token] {
    while let [Token::Space, rest @ ..] | [rest @ .., Token::Space] = t {
        t = rest;
    }
    t
}

fn tests(tokens: &[Token], i: &mut usize) -> Result<Vec<Test>, String> {
    let mut list = vec![];
    while let Some(t) = tokens.get(*i) {
        *i += 1;
        let next = tokens.get(*i);
        list.push(match (t, next) {
            (Token::Char('*'), _) => continue,
            (Token::Ident(n), _) => Test::Name(n.clone()),
            (Token::Hash(n), _) => Test::Id(n.clone()),
            (Token::Char('.'), Some(Token::Ident(n))) => {
                *i += 1;
                Test::Class(n.clone())
            }
            (Token::Char(':'), Some(Token::Ident(n))) => {
                *i += 1;
                match n.as_str() {
                    "first-child" => Test::First,
                    "last-child" => Test::Last,
                    "root" => Test::Root,
                    _ => Test::State(States::named(n).ok_or(format!("unknown state :{n}"))?),
                }
            }
            (Token::Char(':'), Some(Token::Function(n, inner)))
                if n == "drop" && *trim(inner) == [Token::Ident("active".into())] =>
            {
                *i += 1;
                Test::State(States::DROP)
            }
            (Token::Char(':'), Some(Token::Function(n, inner))) if n == "not" => {
                *i += 1;
                let inner = trim(inner);
                let mut at = 0;
                let t = tests(inner, &mut at)?;
                if t.is_empty() || at < inner.len() {
                    return Err("unsupported :not()".into());
                }
                Test::Not(t)
            }
            _ => {
                *i -= 1;
                break;
            }
        });
    }
    Ok(list)
}

fn selector(tokens: &[Token]) -> Result<Selector, String> {
    let (mut parts, mut i) = (vec![], 0);
    loop {
        let start = i;
        let t = tests(tokens, &mut i)?;
        if i == start {
            return Err("expected a selector".into());
        }
        let mut direct = false;
        while let Some(t) = tokens.get(i) {
            match t {
                Token::Space => {}
                Token::Char('>') if !direct => direct = true,
                Token::Char(c @ ('>' | '+' | '~' | '[' | ':' | '&')) => {
                    return Err(format!("unsupported selector: {c}"))
                }
                _ => break,
            }
            i += 1;
        }
        let done = i == tokens.len();
        if done && direct {
            return Err("selector ends with >".into());
        }
        parts.push((t, direct));
        if done {
            let weight = parts.iter().flat_map(|(t, _)| t).map(Test::weight).sum();
            return Ok(Selector { parts, weight });
        }
    }
}

pub fn parse(text: &str) -> Sheet {
    let mut r = Reader { rest: text.chars().peekable(), line: 1 };
    let mut sheet = Sheet::default();
    loop {
        let (head, end) = r.until(&['{', ';', '}']);
        let line = r.line;
        let mut problem = |text: String| sheet.problems.push(Problem { line, text });
        match (&head[..], end) {
            ([], None) => return sheet,
            ([], Some(';')) => {}
            ([Token::At(name), Token::Space, Token::Ident(color), Token::Space, value @ ..], Some(';'))
                if name == "define-color" =>
            {
                sheet.colors.push((color.clone(), value.to_vec()));
            }
            ([Token::At(name), ..], end) => {
                problem(format!("@{name} is not supported"));
                if end == Some('{') {
                    r.skip_block();
                }
            }
            (head, Some('{')) => {
                let selectors: Result<Vec<_>, _> = split(head, ',').map(selector).collect();
                let declarations = declarations(&mut r, &mut sheet.problems);
                match selectors {
                    Ok(selectors) => sheet.rules.push(Rule { selectors, declarations: Rc::new(declarations) }),
                    Err(text) => sheet.problems.push(Problem { line, text }),
                }
            }
            (_, end) => {
                problem("expected { after a selector".into());
                if end.is_none() {
                    return sheet;
                }
            }
        }
    }
}

fn declarations(r: &mut Reader, problems: &mut Vec<Problem>) -> Vec<Declaration> {
    let mut list = vec![];
    loop {
        let (tokens, end) = r.until(&[';', '}', '{']);
        let line = r.line;
        let mut problem = |text: &str| problems.push(Problem { line, text: text.into() });
        if end == Some('{') {
            problem("rules inside rules are not supported");
            r.skip_block();
            continue;
        }
        let colon = tokens.iter().position(|t| *t == Token::Char(':'));
        match (tokens.first(), colon) {
            (None, _) => {}
            (Some(Token::Ident(name)), Some(colon)) if trim(&tokens[..colon]).len() == 1 => {
                let mut value = trim(&tokens[colon + 1..]);
                let mut important = false;
                if let [rest @ .., Token::Char('!'), Token::Ident(word)] = value {
                    important = word == "important";
                    value = trim(rest);
                }
                if value.is_empty() {
                    problem("missing value");
                } else {
                    // Names of custom properties are case sensitive.
                    let name = if name.starts_with("--") { name.clone() } else { name.to_ascii_lowercase() };
                    list.push(Declaration { name, value: value.to_vec(), important, line });
                }
            }
            _ => problem("expected a property and a value"),
        }
        if end != Some(';') {
            if end.is_none() {
                problem("missing }");
            }
            return list;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element<'a>(name: &'a str, classes: &'a [String], states: States) -> Element<'a> {
        Element { name, id: "", classes, states, index: 0, count: 2 }
    }

    #[test]
    fn selectors_match() {
        let (flat, none) = (["flat".to_string()], []);
        let path = [
            element("window", &none, States::BACKDROP),
            element("box", &none, States::default()),
            element("button", &flat, States(States::HOVER.0 | States::ACTIVE.0)),
            element("label", &none, States::default()),
        ];
        let matches = |s: &str| {
            let sheet = parse(&format!("{s} {{ color: red }}"));
            assert_eq!(sheet.problems, [], "{s}");
            sheet.rules[0].selectors.iter().any(|s| s.matches(&path))
        };
        for yes in [
            "label",
            "*",
            "button label",
            "button > label",
            "window label",
            "box > button.flat:hover:active > label",
            "window:backdrop label",
            ":root box label",
            "label:first-child",
            "entry, label",
            "label:not(:hover)",
            "window > box label",
            "*>label",
        ] {
            assert!(matches(yes), "{yes}");
        }
        for no in [
            "button",
            "box > label",
            "button:disabled label",
            "label.flat",
            "label:last-child",
            "label:root",
            "button:not(.flat) label",
            "#x",
            "label label",
            "window > button label",
        ] {
            assert!(!matches(no), "{no}");
        }
    }

    #[test]
    fn mistakes_cost_one_rule() {
        let s = parse("a { b: c; d; e: f }\n@media x { y { z: 1 } }\nq[r] { s: t }\nbutton { color: rgba(1, 2, 3, .5) !important }");
        assert_eq!(s.rules.len(), 2);
        assert_eq!(s.rules[0].declarations.len(), 2);
        assert!(s.rules[1].declarations[0].important);
        let lines: Vec<u32> = s.problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, [1, 2, 3], "{:?}", s.problems);
    }

    #[test]
    fn weights() {
        let w = |s: &str| parse(&format!("{s} {{}}")).rules[0].selectors[0].weight;
        assert!(w("#a") > w(".a.b.c") && w(".a") > w("a b c") && w("a:hover") > w("a") && w("a:not(.b)") == w("a.b"));
    }
}
