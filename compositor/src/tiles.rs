// SPDX-License-Identifier: MIT
//! Tiles: how the windows of a workspace share its room, as in COSMIC. The room is split
//! in two or more parts, next to each other or one above the other, and those can be
//! split again. This only does the sums.
use crate::screen::Rect;
use bwwm::{BOTTOM, LEFT, RIGHT, TOP};

/// Between windows, and around them.
pub const GAP: i32 = 8;

/// Layer number and record index.
pub type Key = (u32, u32);
/// The smallest size that a window can have.
pub type Least<'a> = &'a dyn Fn(Key) -> (i32, i32);

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Window(Key),
    Split(Split),
}

#[derive(Clone, Debug, PartialEq)]
struct Split {
    /// Whether the parts are next to each other.
    across: bool,
    /// With their shares, which add up to 1.
    parts: Vec<(f64, Node)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    root: Option<Node>,
    /// The one in use last. New ones go next to it.
    pub last: Option<Key>,
}

bw_abi::keep!(
    enum Node {
        Window(key),
        Split(split),
    }
);
bw_abi::keep!(struct Split { across, parts });
bw_abi::keep!(struct Tree { root, last });

/// As a number in a text.
const WHOLE: f64 = 1e6;

fn number(text: &mut &str) -> Option<u32> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, rest) = text.split_at(end);
    *text = rest;
    number.parse().ok()
}

fn is_across(edge: u32) -> bool {
    edge & (LEFT | RIGHT) != 0
}

/// Whether it's the edge where things end.
fn is_end(edge: u32) -> bool {
    edge & (RIGHT | BOTTOM) != 0
}

impl Split {
    /// Of these two in this order.
    fn halves(across: bool, first: Node, second: Node) -> Node {
        Node::Split(Split { across, parts: vec![(0.5, first), (0.5, second)] })
    }

    fn least(&self, least: Least) -> Vec<i32> {
        let along = |n: &Node| if self.across { n.least(least).0 } else { n.least(least).1 };
        self.parts.iter().map(|(_, n)| along(n)).collect()
    }

    fn sizes(&self, room: i32, least: Least) -> Vec<i32> {
        let count = self.parts.len();
        let free = (room - GAP * (count as i32 - 1)).max(count as i32) as f64;
        let least: Vec<f64> = self.least(least).into_iter().map(|l| l.max(1) as f64).collect();
        let all: f64 = least.iter().sum();
        let mut sizes = least.clone();
        if all >= free {
            // Too little for everyone.
            sizes.iter_mut().for_each(|s| *s *= free / all);
        } else {
            // Those that need more than their share get that, and the others share the rest.
            let mut fixed = vec![false; count];
            loop {
                let of = |fixed: &[bool], f: &dyn Fn(usize) -> f64, which: bool| -> f64 {
                    (0..count).filter(|i| fixed[*i] == which).map(f).sum()
                };
                let rest = free - of(&fixed, &|i| least[i], true);
                let shares = of(&fixed, &|i| self.parts[i].0, false);
                for i in (0..count).filter(|i| !fixed[*i]) {
                    sizes[i] = rest * self.parts[i].0 / shares;
                }
                let small = (0..count).filter(|i| !fixed[*i] && sizes[*i] < least[*i]).collect::<Vec<_>>();
                if small.is_empty() {
                    break;
                }
                for i in small {
                    (fixed[i], sizes[i]) = (true, least[i]);
                }
            }
        }
        // Round so that nothing is lost.
        let (mut at, mut done) = (0.0, 0);
        let whole = |s: f64| {
            at += s;
            let size = at.round() as i32 - done;
            done += size;
            size
        };
        sizes.into_iter().map(whole).collect()
    }

    /// Where each part is.
    fn places(&self, area: Rect, least: Least) -> Vec<Rect> {
        let mut at = if self.across { area.x } else { area.y };
        let place = |size: i32| {
            let r = if self.across { Rect { x: at, w: size, ..area } } else { Rect { y: at, h: size, ..area } };
            at += size + GAP;
            r
        };
        self.sizes(if self.across { area.w } else { area.h }, least).into_iter().map(place).collect()
    }

    /// Put something at this place, with as much room as the others have on average.
    fn put(&mut self, at: usize, node: Node) {
        let share = 1.0 / self.parts.len() as f64;
        self.parts.insert(at, (share, node));
        self.even_out();
    }

    fn even_out(&mut self) {
        let all: f64 = self.parts.iter().map(|p| p.0).sum();
        self.parts.iter_mut().for_each(|p| p.0 /= all);
    }

    /// Take one out. If its room isn't for all others evenly, the one before it gets it, or
    /// else the one after it.
    fn take(&mut self, at: usize, evenly: bool) -> Node {
        let (share, node) = self.parts.remove(at);
        if evenly {
            self.even_out();
        } else if let Some(p) = self.parts.get_mut(at.saturating_sub(1)) {
            p.0 += share;
        }
        node
    }

    fn part_with(&self, key: Key) -> Option<usize> {
        self.parts.iter().position(|(_, n)| n.has(key))
    }

    /// The part next to this one, on the side of an edge.
    fn beside(&self, i: usize, edge: u32) -> Option<usize> {
        let i = if is_end(edge) { i + 1 } else { i.checked_sub(1)? };
        (self.across == is_across(edge) && i < self.parts.len()).then_some(i)
    }
}

impl Node {
    fn has(&self, key: Key) -> bool {
        match self {
            Node::Window(k) => *k == key,
            Node::Split(s) => s.parts.iter().any(|(_, n)| n.has(key)),
        }
    }

    fn windows(&self) -> Vec<Key> {
        match self {
            Node::Window(k) => vec![*k],
            Node::Split(s) => s.parts.iter().flat_map(|(_, n)| n.windows()).collect(),
        }
    }

    fn least(&self, least: Least) -> (i32, i32) {
        match self {
            Node::Window(k) => least(*k),
            Node::Split(s) => {
                let all = s.parts.iter().map(|(_, n)| n.least(least));
                let gaps = GAP * (s.parts.len() as i32 - 1);
                let (w, h): (Vec<i32>, Vec<i32>) = all.unzip();
                let most = |v: &[i32]| v.iter().copied().max().unwrap_or(0);
                let sum = |v: &[i32]| v.iter().sum::<i32>() + gaps;
                if s.across {
                    (sum(&w), most(&h))
                } else {
                    (most(&w), sum(&h))
                }
            }
        }
    }

    fn places(&self, area: Rect, least: Least, to: &mut Vec<(Key, Rect)>) {
        match self {
            Node::Window(k) => to.push((*k, area)),
            Node::Split(s) => {
                s.parts.iter().zip(s.places(area, least)).for_each(|((_, n), r)| n.places(r, least, to));
            }
        }
    }

    /// See [`Tree::write`].
    fn write(&self, id: &dyn Fn(Key) -> Option<u32>, to: &mut String) {
        match self {
            Node::Window(k) => *to += &id(*k).unwrap_or_default().to_string(),
            Node::Split(s) => {
                to.push(if s.across { '[' } else { '(' });
                for (i, (share, n)) in s.parts.iter().enumerate() {
                    *to += &format!("{}{}:", if i > 0 { " " } else { "" }, ((share * WHOLE).round() as u32).max(1));
                    n.write(id, to);
                }
                to.push(if s.across { ']' } else { ')' });
            }
        }
    }

    /// Takes it from the start of the text.
    fn read(text: &mut &str, depth: usize) -> Option<Node> {
        let across = text.starts_with('[');
        if !across && !text.starts_with('(') {
            return Some(Node::Window((0, number(text)?)));
        }
        let mut parts = vec![];
        while !text.starts_with([']', ')']) {
            // The bracket, or the space after the last one.
            *text = text.get(1..)?;
            let share = number(text).filter(|s| *s > 0)?;
            *text = text.strip_prefix(':')?;
            parts.push((share as f64, Node::read(text, depth.checked_sub(1)?)?));
        }
        *text = text.strip_prefix(if across { ']' } else { ')' })?;
        let mut s = Split { across, parts };
        s.even_out();
        Some(Node::Split(s))
    }

    fn rename(&mut self, name: &dyn Fn(Key) -> Key) {
        match self {
            Node::Window(k) => *k = name(*k),
            Node::Split(s) => s.parts.iter_mut().for_each(|(_, n)| n.rename(name)),
        }
    }

    /// Splits with a single part are none.
    fn tidy(self) -> Option<Node> {
        let Node::Split(Split { across, parts }) = self else { return Some(self) };
        let mut parts: Vec<_> = parts.into_iter().filter_map(|(share, n)| Some((share, n.tidy()?))).collect();
        if parts.len() < 2 {
            return parts.pop().map(|p| p.1);
        }
        let mut s = Split { across, parts };
        s.even_out();
        Some(Node::Split(s))
    }

    /// Whether it was here.
    fn remove(&mut self, key: Key, evenly: bool) -> bool {
        let Node::Split(s) = self else { return false };
        let Some(i) = s.part_with(key) else { return false };
        if s.parts[i].1 == Node::Window(key) {
            s.take(i, evenly);
            true
        } else {
            s.parts[i].1.remove(key, evenly)
        }
    }

    fn insert(&mut self, key: Key, beside: Key, edge: u32) {
        match self {
            Node::Window(k) if *k == beside => {
                let (a, b) = (Node::Window(*k), Node::Window(key));
                let (a, b) = if is_end(edge) { (a, b) } else { (b, a) };
                *self = Split::halves(is_across(edge), a, b);
            }
            Node::Window(_) => {}
            Node::Split(s) => {
                let Some(i) = s.part_with(beside) else { return };
                if s.across == is_across(edge) && s.parts[i].1 == Node::Window(beside) {
                    s.parts[i].0 /= 2.0;
                    s.parts.insert(i + is_end(edge) as usize, (s.parts[i].0, Node::Window(key)));
                } else {
                    s.parts[i].1.insert(key, beside, edge);
                }
            }
        }
    }

    /// Whether anything is next to a window on this side.
    fn has_beside(&self, key: Key, edge: u32) -> bool {
        let Node::Split(s) = self else { return false };
        let Some(i) = s.part_with(key) else { return false };
        s.beside(i, edge).is_some() || s.parts[i].1.has_beside(key, edge)
    }

    /// Whether it could be done.
    fn resize(&mut self, key: Key, edge: u32, to: i32, area: Rect, least: Least) -> bool {
        let Node::Split(s) = self else { return false };
        let Some(i) = s.part_with(key) else { return false };
        let places = s.places(area, least);
        if s.parts[i].1.resize(key, edge, to, places[i], least) {
            return true;
        }
        let Some(j) = s.beside(i, edge) else { return false };
        let (a, b) = (i.min(j), i.max(j));
        let along = |r: Rect| if s.across { (r.x, r.w) } else { (r.y, r.h) };
        let mut sizes: Vec<i32> = places.iter().map(|r| along(*r).1).collect();
        let (all, needs) = (sizes[a] + sizes[b], s.least(least));
        // Where the first one ends, whichever of the two edges this is.
        let size = if is_end(edge) { to } else { to - GAP } - along(places[a]).0;
        let (from, up_to) = (needs[a].max(1), all - needs[b].max(1));
        if from <= up_to {
            sizes[a] = size.clamp(from, up_to);
            sizes[b] = all - sizes[a];
            s.parts.iter_mut().zip(sizes).for_each(|(p, size)| p.0 = size as f64);
            s.even_out();
        }
        true
    }

    /// Whether it could be done inside of this one.
    fn shift(&mut self, key: Key, edge: u32) -> bool {
        let Node::Split(s) = self else { return false };
        let Some(i) = s.part_with(key) else { return false };
        if s.parts[i].1.shift(key, edge) {
            return true;
        }
        let Some(j) = s.beside(i, edge) else { return false };
        if s.parts[i].1 != Node::Window(key) {
            // Out of a split, and next to that.
            s.parts[i].1.remove(key, true);
            s.put(i + is_end(edge) as usize, Node::Window(key));
        } else if let Node::Window(_) = s.parts[j].1 {
            // The two change places, and the sizes stay.
            let (a, b) = (i.min(j), i.max(j));
            let (left, right) = s.parts.split_at_mut(b);
            std::mem::swap(&mut left[a].1, &mut right[0].1);
        } else {
            // Into the split next to it.
            let node = s.take(i, true);
            let j = if j > i { j - 1 } else { j };
            if let Node::Split(to) = &mut s.parts[j].1 {
                let at = if to.across == is_across(edge) && is_end(edge) { 0 } else { to.parts.len() };
                to.put(at, node);
            }
        }
        true
    }

    fn turn(&mut self, key: Key) {
        let Node::Split(s) = self else { return };
        let Some(i) = s.part_with(key) else { return };
        match &mut s.parts[i].1 {
            Node::Window(_) => s.across = !s.across,
            n => n.turn(key),
        }
    }
}

impl Tree {
    pub fn has(&self, key: Key) -> bool {
        self.root.as_ref().is_some_and(|r| r.has(key))
    }

    /// Where each window goes.
    pub fn places(&self, area: Rect, least: Least) -> Vec<(Key, Rect)> {
        let mut all = vec![];
        self.root.iter().for_each(|r| r.places(area, least, &mut all));
        all
    }

    /// As text, with an id for each window. `[300000:7 700000:(500000:8 500000:9)]` means: 7
    /// has three tenths of the width. The rest is for 8, and 9 below it.
    pub fn write(&self, id: impl Fn(Key) -> Option<u32>) -> String {
        let mut tree = self.clone();
        tree.keep(|k| id(k).is_some());
        let mut text = String::new();
        tree.root.iter().for_each(|r| r.write(&id, &mut text));
        text
    }

    /// The other way around. The keys have the ids, and 0.
    pub fn read(mut text: &str) -> Option<Tree> {
        let root = Node::read(&mut text, 50).filter(|_| text.is_empty())?.tidy();
        let mut windows = root.as_ref()?.windows();
        windows.sort();
        let is_good = windows.windows(2).all(|w| w[0] != w[1]);
        is_good.then_some(Tree { root, last: None })
    }

    /// The same for other windows, without those that there is none for.
    pub fn with(&self, other: impl Fn(Key) -> Option<Key>) -> Tree {
        let mut tree = Tree { root: self.root.clone(), last: None };
        tree.keep(|k| other(k).is_some());
        tree.root.iter_mut().for_each(|r| r.rename(&|k| other(k).unwrap_or(k)));
        tree
    }

    /// Whether all windows have the same places.
    pub fn is_like(&self, other: &Tree) -> bool {
        self.root == other.root
    }

    fn tidy(&mut self) {
        self.root = self.root.take().and_then(Node::tidy);
        self.last = self.last.filter(|k| self.has(*k));
    }

    /// Take out all but these.
    pub fn keep(&mut self, keeps: impl Fn(Key) -> bool) {
        let Some(root) = &mut self.root else { return };
        let gone: Vec<Key> = root.windows().into_iter().filter(|k| !keeps(*k)).collect();
        for key in &gone {
            match &mut self.root {
                Some(Node::Window(k)) if k == key => self.root = None,
                Some(r) => _ = r.remove(*key, false),
                None => {}
            }
            // One that is next to it may be the only one there now.
            self.tidy();
        }
    }

    /// Add a window next to the one in use last, or else the largest one, along the
    /// longer side of that.
    pub fn add(&mut self, key: Key, area: Rect, least: Least, evenly: bool) {
        let places = self.places(area, least);
        let last = places.iter().find(|(k, _)| !evenly && self.last == Some(*k));
        // The first one of those that are equally large.
        let size = |r: &Rect| r.w as i64 * r.h as i64;
        let largest = || places.iter().rev().max_by_key(|(_, r)| size(r));
        let beside = last.or_else(largest);
        let edge = beside.map_or(RIGHT, |(_, r)| if r.w >= r.h { RIGHT } else { BOTTOM });
        self.insert(key, beside.map(|b| b.0), edge);
    }

    /// Add a window on this side of another one, or as the only one.
    pub fn insert(&mut self, key: Key, beside: Option<Key>, edge: u32) {
        match (&mut self.root, beside) {
            (Some(r), Some(b)) => r.insert(key, b, edge),
            (None, _) => self.root = Some(Node::Window(key)),
            _ => {}
        }
    }

    /// Where something would go that is dropped here: next to which one, and on which
    /// side of it.
    pub fn at(&self, (x, y): (i32, i32), area: Rect, least: Least) -> (Option<Key>, u32) {
        let far = |r: &Rect| (r.x - x).max(x - r.x - r.w + 1).max(r.y - y).max(y - r.y - r.h + 1).max(0);
        let Some((key, r)) = self.places(area, least).into_iter().min_by_key(|(_, r)| far(r)) else {
            return (None, RIGHT);
        };
        let from_middle = |v: i32, at: i32, size: i32| (2 * (v - at) - size) as f64 / size as f64;
        let (dx, dy) = (from_middle(x, r.x, r.w), from_middle(y, r.y, r.h));
        let edge = match dx.abs() >= dy.abs() {
            true if dx < 0.0 => LEFT,
            true => RIGHT,
            false if dy < 0.0 => TOP,
            false => BOTTOM,
        };
        (Some(key), edge)
    }

    /// Whether the user can move this edge of a window.
    pub fn has_beside(&self, key: Key, edge: u32) -> bool {
        self.root.as_ref().is_some_and(|r| r.has_beside(key, edge))
    }

    /// Move an edge of a window to this place, as far as possible.
    pub fn resize(&mut self, key: Key, edge: u32, to: i32, area: Rect, least: Least) {
        self.root.iter_mut().for_each(|r| _ = r.resize(key, edge, to, area, least));
    }

    /// Move a window in a direction. False if it is at that edge of all already.
    pub fn shift(&mut self, key: Key, edge: u32) -> bool {
        let Some(root) = &mut self.root else { return false };
        if !root.shift(key, edge) {
            match root {
                Node::Window(_) => return false,
                Node::Split(s) if s.across == is_across(edge) => {
                    if s.parts.iter().any(|(_, n)| *n == Node::Window(key)) {
                        return false;
                    }
                    let i = s.part_with(key);
                    i.into_iter().for_each(|i| _ = s.parts[i].1.remove(key, true));
                    s.put(if is_end(edge) { s.parts.len() } else { 0 }, Node::Window(key));
                }
                Node::Split(_) => {
                    root.remove(key, true);
                    let (all, one) = (root.clone(), Node::Window(key));
                    let (a, b) = if is_end(edge) { (all, one) } else { (one, all) };
                    *root = Split::halves(is_across(edge), a, b);
                }
            }
        }
        self.tidy();
        true
    }

    /// Have a window and those that it shares its room with above each other instead of
    /// next to each other, or the other way around.
    pub fn turn(&mut self, key: Key) {
        self.root.iter_mut().for_each(|r| r.turn(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 8, y: 8, w: 1008, h: 608 };
    const NONE: Least = &|_| (0, 0);

    fn tree(count: u32) -> Tree {
        let mut t = Tree::default();
        for i in 1..=count {
            t.add((0, i), AREA, NONE, false);
            t.last = Some((0, i));
        }
        t
    }

    /// Such as `[1 (2 3)]`: 1 is next to 2 above 3.
    fn text(t: &Tree) -> String {
        fn one(n: &Node) -> String {
            match n {
                Node::Window(k) => k.1.to_string(),
                Node::Split(s) => {
                    let parts: Vec<String> = s.parts.iter().map(|(_, n)| one(n)).collect();
                    let (a, b) = if s.across { ('[', ']') } else { ('(', ')') };
                    format!("{a}{}{b}", parts.join(" "))
                }
            }
        }
        t.root.as_ref().map_or(String::new(), one)
    }

    fn place(t: &Tree, i: u32, least: Least) -> (i32, i32, i32, i32) {
        let r = t.places(AREA, least).into_iter().find(|(k, _)| k.1 == i).unwrap().1;
        (r.x, r.y, r.w, r.h)
    }

    #[test]
    fn adding_and_removing() {
        assert_eq!(place(&tree(1), 1, NONE), (8, 8, 1008, 608));
        let mut t = tree(4);
        assert_eq!(text(&t), "[1 (2 [3 4])]");
        assert_eq!(place(&t, 1, NONE), (8, 8, 500, 608));
        assert_eq!(place(&t, 2, NONE), (516, 8, 500, 300));
        assert_eq!(place(&t, 4, NONE), (770, 316, 246, 300));
        t.keep(|k| k.1 != 2);
        assert_eq!(text(&t), "[1 [3 4]]");
        t.keep(|k| k.1 == 4);
        assert_eq!((text(&t), t.last), ("4".into(), Some((0, 4))));
        t.keep(|_| false);
        assert_eq!(t, Tree::default());
        (1..=4).for_each(|i| t.add((0, i), AREA, NONE, true));
        assert_eq!(text(&t), "[(1 3) (2 4)]");
    }

    #[test]
    fn as_text() {
        let mut t = tree(4);
        t.resize((0, 1), RIGHT, 308, AREA, NONE);
        let all = t.write(|k| Some(k.1 + 10));
        assert_eq!(all, "[300000:11 700000:(500000:12 500000:[500000:13 500000:14])]");
        assert_eq!(t.write(|k| (k.1 != 2 && k.1 != 4).then_some(k.1)), "[300000:1 700000:3]");
        assert_eq!((Tree::default().write(|_| None), Tree::read("")), (String::new(), None));
        let same = Tree::read(&all).unwrap().with(|k| Some((0, k.1 - 10)));
        assert_eq!(same.places(AREA, NONE), t.places(AREA, NONE));
        assert!(same.with(|k| (k.1 == 3).then_some((1, 1))).is_like(&Tree::read("1").unwrap().with(|_| Some((1, 1)))));
        for wrong in [
            "[",
            "[]",
            "x",
            "[1:1 1:1]",
            "[1:1 1:2)",
            "[1:1 1:2] ",
            "[0:1 1:2]",
            "[1:1  1:2]",
            "[é:1]",
            "[1:1é1:2]",
            "99999999999",
        ] {
            assert_eq!(Tree::read(wrong), None, "{wrong}");
        }
        assert_eq!(Tree::read(&"[1:".repeat(100_000)), None);
    }

    #[test]
    fn dropping() {
        let mut t = tree(2);
        assert_eq!(t.at((20, 300), AREA, NONE), (Some((0, 1)), LEFT));
        assert_eq!(t.at((260, 20), AREA, NONE), (Some((0, 1)), TOP));
        assert_eq!(t.at((5000, 300), AREA, NONE), (Some((0, 2)), RIGHT));
        assert_eq!(Tree::default().at((0, 0), AREA, NONE).0, None);
        t.insert((0, 3), Some((0, 2)), LEFT);
        t.insert((0, 4), Some((0, 1)), TOP);
        assert_eq!(text(&t), "[(4 1) 3 2]");
    }

    #[test]
    fn smallest_sizes() {
        let mut t = tree(3);
        let least: Least = &|k| if k.1 == 2 { (700, 0) } else { (100, 100) };
        assert_eq!(place(&t, 1, least), (8, 8, 300, 608));
        assert_eq!(place(&t, 3, least).2, 700);
        // More than there is.
        assert_eq!(place(&t, 1, &|_| (3000, 50)).2, 500);
        // The user can't get below that either.
        t.resize((0, 1), RIGHT, 5000, AREA, &|_| (200, 200));
        assert_eq!(place(&t, 1, NONE).2, 800);
        t.resize((0, 3), LEFT, 0, AREA, &|_| (200, 200));
        assert_eq!(place(&t, 1, NONE).2, 200);
        t.resize((0, 3), TOP, 408, AREA, NONE);
        assert_eq!(place(&t, 3, NONE), (216, 408, 800, 208));
        assert_eq!(place(&t, 2, NONE), (216, 8, 800, 392));
        // Nothing is there.
        t.resize((0, 3), RIGHT, 500, AREA, NONE);
        assert_eq!(place(&t, 3, NONE), (216, 408, 800, 208));
        assert!(t.has_beside((0, 3), LEFT) && !t.has_beside((0, 3), BOTTOM) && !t.has_beside((0, 1), TOP));
    }

    #[test]
    fn moving() {
        let mut t = tree(3);
        let mut go = |i: u32, edge: u32| (t.shift((0, i), edge), text(&t));
        assert_eq!(go(1, LEFT), (false, "[1 (2 3)]".into()));
        assert_eq!(go(2, BOTTOM), (true, "[1 (3 2)]".into()));
        // Into a split, out of it, and past it.
        assert_eq!(go(1, RIGHT), (true, "(3 2 1)".into()));
        assert_eq!(go(1, RIGHT), (true, "[(3 2) 1]".into()));
        assert_eq!(go(1, RIGHT), (false, "[(3 2) 1]".into()));
        assert_eq!(go(2, LEFT), (true, "[2 3 1]".into()));
        assert_eq!(go(2, RIGHT), (true, "[3 2 1]".into()));
        assert_eq!(go(1, TOP), (true, "(1 [3 2])".into()));
        assert_eq!(go(3, BOTTOM), (true, "(1 2 3)".into()));
        t.turn((0, 1));
        assert_eq!(text(&t), "[1 2 3]");
        // Those that stay share the room evenly.
        assert_eq!([1, 2, 3].map(|i| place(&t, i, NONE).2), [331, 330, 331]);
    }

    #[test]
    fn anything() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as u32 % n
        };
        let mut t = Tree::default();
        let least: Least = &|k| (k.1 as i32 % 60, k.1 as i32 % 40);
        let mut there = std::collections::BTreeSet::new();
        for i in 0..20_000u32 {
            let edge = [TOP, BOTTOM, LEFT, RIGHT][next(4) as usize];
            let one = there.iter().nth(next(there.len().max(1) as u32) as usize).copied();
            match (next(6), one) {
                (0, _) if there.len() < 9 => {
                    t.add((0, i), AREA, least, next(2) == 0);
                    there.insert((0, i));
                }
                (1, Some(k)) => {
                    there.remove(&k);
                    t.keep(|o| o != k);
                }
                (2, Some(k)) => drop(t.shift(k, edge)),
                (3, Some(k)) => t.resize(k, edge, next(1200) as i32 - 100, AREA, least),
                (4, Some(k)) => t.turn(k),
                (5, _) if there.len() < 9 => {
                    let (beside, edge) = t.at((next(1200) as i32, next(700) as i32), AREA, least);
                    t.insert((0, i), beside, edge);
                    there.insert((0, i));
                }
                _ => {}
            }
            t.last = one;
            let places = t.places(AREA, least);
            assert_eq!(places.iter().map(|p| p.0).collect::<std::collections::BTreeSet<_>>(), there, "round {i}");
            assert_eq!(places.len(), there.len());
            for (n, (_, a)) in places.iter().enumerate() {
                assert!(a.w > 0 && a.h > 0 && a.x >= 8 && a.y >= 8, "round {i}: {a:?}");
                assert!(a.x + a.w <= 1016 && a.y + a.h <= 616, "round {i}: {a:?} in {}", text(&t));
                let apart = |b: &Rect| {
                    a.x + a.w + GAP <= b.x || b.x + b.w + GAP <= a.x || a.y + a.h + GAP <= b.y || b.y + b.h + GAP <= a.y
                };
                assert!(places[..n].iter().all(|(_, b)| apart(b)), "round {i}: {}", text(&t));
            }
        }
    }
}
