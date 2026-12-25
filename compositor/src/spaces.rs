// SPDX-License-Identifier: MIT
//! Workspaces. Each monitor has a row of its own, and shows one of them. The last one
//! is always empty, so that there is one to go to, and others go away when they are
//! empty and not shown.
//!
//! If a monitor goes, its workspaces join those of the main one. They go back when it
//! returns, with what is on them by then.
use std::collections::BTreeSet;

struct Space {
    /// Never used again for another one.
    id: u32,
    /// The id of the monitor that it is really from, and whether it was shown there.
    home: Option<(u32, bool)>,
    /// Whether its windows are tiles. Until it is used or the user says so, that is as in
    /// the settings.
    tiled: Option<bool>,
}

#[derive(Default)]
struct Row {
    list: Vec<Space>,
    shown: usize,
}

impl Row {
    fn remove(&mut self, i: usize) -> Space {
        if self.shown > i || self.shown + 1 == self.list.len() {
            self.shown = self.shown.saturating_sub(1);
        }
        self.list.remove(i)
    }
}

bw_abi::keep!(struct Space { id, home, tiled });
bw_abi::keep!(struct Row { list, shown });
bw_abi::keep!(struct Spaces { rows, last });

#[derive(Default)]
pub struct Spaces {
    /// For each monitor.
    rows: Vec<Row>,
    last: u32,
}

impl Spaces {
    /// The one that a monitor shows.
    pub fn shown(&self, monitor: usize) -> u32 {
        self.rows.get(monitor).map_or(0, |r| r.list[r.shown].id)
    }

    pub fn is_shown(&self, id: u32) -> bool {
        self.rows.iter().any(|r| r.list[r.shown].id == id)
    }

    /// The monitor, and the place in its row.
    pub fn find(&self, id: u32) -> Option<(usize, usize)> {
        self.rows.iter().enumerate().find_map(|(m, r)| Some((m, r.list.iter().position(|s| s.id == id)?)))
    }

    /// Those of a monitor.
    pub fn row(&self, monitor: usize) -> impl Iterator<Item = u32> + '_ {
        self.rows.get(monitor).into_iter().flat_map(|r| r.list.iter().map(|s| s.id))
    }

    /// Whether this one exists and wasn't shown yet.
    pub fn show(&mut self, monitor: usize, place: usize) -> bool {
        let Some(row) = self.rows.get_mut(monitor).filter(|r| place < r.list.len() && place != r.shown) else {
            return false;
        };
        row.shown = place;
        true
    }

    fn get(&self, id: u32) -> Option<&Space> {
        self.rows.iter().flat_map(|r| &r.list).find(|s| s.id == id)
    }

    /// Whether its windows are tiles, if that was decided.
    pub fn chosen(&self, id: u32) -> Option<bool> {
        self.get(id)?.tiled
    }

    /// `new` is for those where nobody has decided it.
    pub fn is_tiled(&self, id: u32, new: bool) -> bool {
        self.get(id).is_some_and(|s| s.tiled.unwrap_or(new))
    }

    pub fn set_tiled(&mut self, id: u32, tiled: bool) {
        let all = self.rows.iter_mut().flat_map(|r| &mut r.list);
        all.filter(|s| s.id == id).for_each(|s| s.tiled = Some(tiled));
    }

    /// Those that are used stay as they are from now on.
    pub fn settle_tiled(&mut self, used: &BTreeSet<u32>, new: bool) {
        let all = self.rows.iter_mut().flat_map(|r| &mut r.list);
        all.filter(|s| used.contains(&s.id)).for_each(|s| _ = s.tiled.get_or_insert(new));
    }

    /// Add and remove empty ones. Says whether it did.
    pub fn tidy(&mut self, used: &BTreeSet<u32>) -> bool {
        let mut changed = false;
        for row in &mut self.rows {
            for i in (0..row.list.len().saturating_sub(1)).rev() {
                if i != row.shown && !used.contains(&row.list[i].id) {
                    row.remove(i);
                    changed = true;
                }
            }
            let is_empty = |s: &Space| !used.contains(&s.id);
            match &row.list[..] {
                [.., s] if is_empty(s) => {
                    // The one that is shown can be empty too, and is enough then.
                    if row.list.len() > 1 && is_empty(&row.list[row.list.len() - 2]) {
                        row.list.pop();
                        changed = true;
                    }
                }
                _ => {
                    self.last += 1;
                    row.list.push(Space { id: self.last, home: None, tiled: None });
                    changed = true;
                }
            }
        }
        changed
    }

    /// Have the workspaces that a monitor had in an earlier session, before the others, and
    /// show the same one. If it isn't there, they wait on the main one. Says their ids.
    pub fn recall(&mut self, monitors: &[u32], monitor: u32, shown: usize, tiled: &[Option<bool>]) -> Vec<u32> {
        let here = monitors.iter().position(|m| *m == monitor);
        let Some(row) = self.rows.get_mut(here.unwrap_or(0)) else { return vec![] };
        let from = if here.is_some() { 0 } else { row.list.len() };
        for (i, tiled) in tiled.iter().enumerate() {
            self.last += 1;
            let home = here.is_none().then_some((monitor, i == shown));
            row.list.insert(from + i, Space { id: self.last, home, tiled: *tiled });
        }
        if here.is_some() {
            row.shown = shown.min(row.list.len() - 1);
        }
        row.list[from..][..tiled.len()].iter().map(|s| s.id).collect()
    }

    /// There are other monitors. These are their ids, the main one first.
    pub fn arrange(&mut self, old: &[u32], new: &[u32], used: &BTreeSet<u32>) {
        let mut rows: Vec<(Option<u32>, Row)> =
            std::mem::take(&mut self.rows).into_iter().enumerate().map(|(i, r)| (old.get(i).copied(), r)).collect();
        for id in new {
            let known = rows.iter().position(|(o, _)| *o == Some(*id));
            let row = match known {
                Some(i) => rows.remove(i).1,
                None => {
                    // What it had when it left.
                    let mut row = Row::default();
                    for from in self.rows.iter_mut().chain(rows.iter_mut().map(|(_, r)| r)) {
                        let mut i = 0;
                        while i < from.list.len() {
                            let Some((_, shown)) = from.list[i].home.filter(|h| h.0 == *id) else {
                                i += 1;
                                continue;
                            };
                            if shown {
                                row.shown = row.list.len();
                            }
                            row.list.push(Space { home: None, ..from.remove(i) });
                        }
                    }
                    row
                }
            };
            self.rows.push(row);
        }
        // The rest has lost its monitor.
        let mut shows_empty = false;
        for (id, row) in rows {
            let Row { list, shown } = row;
            let main = &mut self.rows[0];
            if main.list.is_empty() {
                main.shown = list[..shown].iter().filter(|s| used.contains(&s.id)).count();
                shows_empty = !used.contains(&list[shown].id);
            }
            for (i, mut s) in list.into_iter().enumerate().filter(|(_, s)| used.contains(&s.id)) {
                s.home = s.home.or(id.map(|id| (id, i == shown)));
                main.list.push(s);
            }
        }
        if let Some(main) = self.rows.first_mut().filter(|_| shows_empty) {
            // The one that is added now.
            main.shown = main.list.len();
        }
        self.tidy(used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &Spaces) -> Vec<(Vec<u32>, u32)> {
        (0..s.rows.len()).map(|m| (s.row(m).collect(), s.shown(m))).collect()
    }

    #[test]
    fn empty_ones() {
        let mut s = Spaces::default();
        let tidy = |s: &mut Spaces, used: &[u32]| {
            let used = used.iter().copied().collect();
            let changed = s.tidy(&used);
            assert!(!s.tidy(&used));
            changed
        };
        s.arrange(&[], &[7], &BTreeSet::new());
        assert_eq!(rows(&s), [(vec![1], 1)]);
        assert!(tidy(&mut s, &[1]));
        assert!(!s.show(0, 0) && !s.show(0, 2) && !s.show(1, 0) && s.show(0, 1));
        assert!(!tidy(&mut s, &[1]));
        assert!(tidy(&mut s, &[1, 2]));
        assert_eq!(rows(&s), [(vec![1, 2, 3], 2)]);
        // It stays while it is shown.
        assert!(tidy(&mut s, &[1]));
        assert_eq!(rows(&s), [(vec![1, 2], 2)]);
        assert!(tidy(&mut s, &[1, 2]));
        assert!(tidy(&mut s, &[2]));
        assert_eq!(rows(&s), [(vec![2, 4], 2)]);
        assert!(tidy(&mut s, &[2, 4]));
        assert!(!tidy(&mut s, &[4, 2]));
        assert!(!tidy(&mut s, &[4]));
        assert_eq!(rows(&s), [(vec![2, 4, 5], 2)]);
        assert!(s.show(0, 1) && tidy(&mut s, &[4]));
        assert_eq!(rows(&s), [(vec![4, 5], 4)]);
    }

    #[test]
    fn tiled() {
        let mut s = Spaces::default();
        s.arrange(&[], &[7], &BTreeSet::new());
        assert!(s.is_tiled(1, true) && !s.is_tiled(1, false) && !s.is_tiled(9, true));
        let used = BTreeSet::from([1]);
        s.settle_tiled(&used, true);
        s.tidy(&used);
        assert!(s.is_tiled(1, false) && !s.is_tiled(2, false));
        s.set_tiled(2, true);
        assert!(s.is_tiled(2, false));
        // It goes with its monitor.
        s.arrange(&[7], &[8], &used);
        assert!(s.is_tiled(1, false));
    }

    #[test]
    fn from_an_earlier_session() {
        let mut s = Spaces::default();
        s.arrange(&[], &[7], &BTreeSet::new());
        assert_eq!(s.recall(&[7], 7, 1, &[None, Some(true), None]), [2, 3, 4]);
        // The other monitor isn't there yet.
        assert_eq!(s.recall(&[7], 8, 1, &[Some(false), None]), [5, 6]);
        let used = BTreeSet::from([2, 3, 5, 6]);
        s.tidy(&used);
        assert_eq!(rows(&s), [(vec![2, 3, 5, 6, 7], 3)]);
        assert_eq!((s.chosen(2), s.chosen(3), s.chosen(5)), (None, Some(true), Some(false)));
        s.arrange(&[7], &[7, 8], &used);
        assert_eq!(rows(&s), [(vec![2, 3, 7], 3), (vec![5, 6, 8], 6)]);
    }

    #[test]
    fn monitors_come_and_go() {
        let mut s = Spaces::default();
        let mut used = BTreeSet::new();
        s.arrange(&[], &[7, 8], &used);
        used.extend([1, 2]);
        s.tidy(&used);
        assert!(s.show(1, 1));
        used.insert(4);
        s.tidy(&used);
        assert_eq!(rows(&s), [(vec![1, 3], 1), (vec![2, 4, 5], 4)]);
        // Another one is the main one.
        s.arrange(&[7, 8], &[8, 7], &used);
        assert_eq!(rows(&s), [(vec![2, 4, 5], 4), (vec![1, 3], 1)]);
        s.arrange(&[8, 7], &[7], &used);
        assert_eq!(rows(&s), [(vec![1, 2, 4, 6], 1)]);
        // What was opened meanwhile stays here.
        s.show(0, 3);
        used.insert(6);
        s.arrange(&[7], &[7, 9], &used);
        s.arrange(&[7, 9], &[7, 8], &used);
        assert_eq!(rows(&s), [(vec![1, 6, 7], 6), (vec![2, 4, 9], 4)]);
        // All others.
        s.arrange(&[7, 8], &[5], &used);
        assert_eq!(rows(&s), [(vec![1, 6, 2, 4, 10], 6)]);
    }
}
