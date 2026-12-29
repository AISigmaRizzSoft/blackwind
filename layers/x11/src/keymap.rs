// SPDX-License-Identifier: MIT
//! The keyboard as the protocol describes it: a table of what is on each key,
//! and eight modifiers.
//!
//! Without the keyboard extension there is only the current layout, and apps
//! are told when it changes. What AltGr types is in the second group, which
//! apps know how to reach.
use bw_abi::{In, Keep, Out, State};
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::io::{Error, Result};
use x11rb_protocol::protocol::xkb::{KTMapEntry, KeySymMap, KeyType};
use xkbcommon::xkb;

const MAX_LAYOUTS: u32 = 4;
/// Modifiers with a name instead of a number, and what is on their keys.
const NAMED: [(&str, u32); 7] = [
    ("NumLock", 0xff7f),
    ("Alt", 0xffe9),
    ("Meta", 0xffe7),
    ("Super", 0xffeb),
    ("Hyper", 0xffed),
    ("LevelThree", LEVEL3_SHIFT),
    ("LevelFive", 0xfe11),
];
/// For AltGr: the key that chooses the second group.
const MODE_SWITCH: u32 = 0xff7e;
const LEVEL3_SHIFT: u32 = 0xfe03;

#[derive(Clone)]
pub struct Named {
    pub name: &'static str,
    pub mods: u8,
    keys: Vec<u8>,
}

/// All of the keyboard, for the extension.
#[derive(Clone)]
pub struct Table {
    /// Ways in which modifiers choose what a key types.
    pub types: Vec<KeyType>,
    pub type_names: Vec<String>,
    /// From key 8 on.
    pub keys: Vec<KeySymMap>,
    pub key_names: Vec<[u8; 4]>,
    pub layouts: Vec<String>,
    /// By key.
    pub modifiers: Vec<u8>,
    pub named: Vec<Named>,
}

impl Table {
    pub fn all_named(&self) -> u16 {
        (1 << self.named.len()) - 1
    }

    /// Which modifiers with names are on a key.
    pub fn named_on(&self, key: u8) -> u16 {
        self.named.iter().enumerate().fold(0, |a, (i, n)| a | (n.keys.contains(&key) as u16) << i)
    }

    /// The type with these levels, one for each combination of modifiers.
    fn type_for(&mut self, count: u8, levels: &[u8]) -> u8 {
        let matters = |bit: usize| (0..256).any(|m| levels[m] != levels[m ^ bit]);
        let mask = (0..8).map(|i| 1 << i).filter(|b| matters(*b)).sum::<usize>();
        let chosen = (1..256).filter(|m| m & !mask == 0 && levels[*m] != 0).map(|m| (m as u8, levels[m]));
        let new = key_type(mask as u8, count, chosen);
        let same = |t: &KeyType| {
            let entries = |t: &KeyType| t.map.iter().map(|e| (u16::from(e.mods_mask), e.level)).collect::<Vec<_>>();
            t.num_levels == count && t.mods_mask == new.mods_mask && entries(t) == entries(&new)
        };
        let i = self.types.iter().position(same).unwrap_or(self.types.len());
        if i == self.types.len() && i < 255 {
            self.types.push(new);
            self.type_names.push(format!("TYPE_{i}"));
        }
        i.min(254) as u8
    }
}

fn key_type(mask: u8, num_levels: u8, chosen: impl Iterator<Item = (u8, u8)>) -> KeyType {
    let entry = |(mods, level)| {
        let mods = u16::from(mods);
        KTMapEntry { active: true, mods_mask: mods.into(), level, mods_mods: mods.into(), mods_vmods: 0u16.into() }
    };
    let mask = u16::from(mask);
    KeyType {
        mods_mask: mask.into(),
        mods_mods: mask.into(),
        mods_vmods: 0u16.into(),
        num_levels,
        has_preserve: false,
        map: chosen.map(entry).collect(),
        preserve: vec![],
    }
}

pub struct Keymap {
    keymap: xkb::Keymap,
    state: xkb::State,
    layout: u32,
    table: OnceCell<Table>,
    /// Keys for each modifier, equally many.
    pub modifiers: [Vec<u8>; 8],
    /// Those that are down
    down: BTreeSet<u8>,
}

/// The modifiers and layouts that are held, latched and locked. The layouts themselves are loaded again.
const MODS: [xkb::StateComponent; 3] = [xkb::STATE_MODS_DEPRESSED, xkb::STATE_MODS_LATCHED, xkb::STATE_MODS_LOCKED];
const LAYOUTS: [xkb::StateComponent; 3] =
    [xkb::STATE_LAYOUT_DEPRESSED, xkb::STATE_LAYOUT_LATCHED, xkb::STATE_LAYOUT_LOCKED];

impl Keep for Keymap {
    fn write(&self, out: &mut Out) -> State {
        let mods = MODS.map(|part| self.state.serialize_mods(part));
        let layouts = LAYOUTS.map(|part| self.state.serialize_layout(part));
        (self.down.clone(), mods, layouts).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let (down, [held, latched, locked], [a, b, c]): (BTreeSet<u8>, [u32; 3], [u32; 3]) = Keep::read(state, from)?;
        let mut k = Keymap::new().map_err(|e| e.to_string())?;
        // It has to know which keys hold what, for when they go up.
        down.iter().for_each(|code| _ = k.update(*code, true));
        k.state.update_mask(held, latched, locked, a, b, c);
        k.layout = k.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        Ok(k)
    }
}

impl Keymap {
    /// The layout comes from the `XKB_DEFAULT_*` variables, or else is US.
    pub fn new() -> Result<Keymap> {
        Keymap::with_layout("")
    }

    fn with_layout(layout: &str) -> Result<Keymap> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        let keymap = xkb::Keymap::new_from_names(&context, "", "", layout, "", None, flags)
            .ok_or_else(|| Error::other("can't load the keyboard layout"))?;
        // Try each key to see what it does.
        let mut modifiers: [Vec<u8>; 8] = Default::default();
        for code in 8..=255u8 {
            let mut state = xkb::State::new(&keymap);
            state.update_key((code as u32).into(), xkb::KeyDirection::Down);
            let on = state.serialize_mods(xkb::STATE_MODS_EFFECTIVE);
            (0..8).filter(|m| on >> m & 1 != 0).for_each(|m| modifiers[m].push(code));
        }
        let most = modifiers.iter().map(Vec::len).max().unwrap_or(0).max(1);
        modifiers.iter_mut().for_each(|m| m.resize(most, 0));
        Ok(Keymap {
            state: xkb::State::new(&keymap),
            keymap,
            layout: 0,
            table: OnceCell::new(),
            modifiers,
            down: BTreeSet::new(),
        })
    }

    /// Takes the codes of the protocol, which are 8 higher than the kernel's.
    /// Returns whether the table is different now.
    pub fn update(&mut self, code: u8, pressed: bool) -> bool {
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        self.state.update_key((code as u32).into(), direction);
        if pressed {
            self.down.insert(code);
        } else {
            self.down.remove(&code);
        }
        let layout = self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        std::mem::replace(&mut self.layout, layout) != layout
    }

    /// The compositor knows them, since other windows may have had the keyboard.
    pub fn set_locks(&mut self, on: u32) {
        let bit = |name: &str| 1u32.checked_shl(self.keymap.mod_get_index(name)).unwrap_or(0);
        let (caps, num) = (bit(xkb::MOD_NAME_CAPS), bit(xkb::MOD_NAME_NUM));
        let get = |part| self.state.serialize_mods(part);
        let mut locked = get(xkb::STATE_MODS_LOCKED) & !(caps | num);
        locked |= if on & bwwm::CAPS_LOCK != 0 { caps } else { 0 };
        locked |= if on & bwwm::NUM_LOCK != 0 { num } else { 0 };
        let (held, latched) = (get(xkb::STATE_MODS_DEPRESSED), get(xkb::STATE_MODS_LATCHED));
        let [a, b, c] = LAYOUTS.map(|part| self.state.serialize_layout(part));
        self.state.update_mask(held, latched, locked, a, b, c);
    }

    /// All keys are up. What is locked stays.
    pub fn release(&mut self) {
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        let layout = self.state.serialize_layout(xkb::STATE_LAYOUT_LOCKED);
        self.state = xkb::State::new(&self.keymap);
        self.down.clear();
        self.state.update_mask(0, 0, locked, 0, 0, layout);
        self.layout = self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
    }

    pub fn active(&self) -> u16 {
        self.state.serialize_mods(xkb::STATE_MODS_EFFECTIVE) as u16 & 0xff
    }

    /// What is held, on until the next key, locked, and all of it.
    pub fn all_modifiers(&self) -> [u32; 4] {
        let get = |part| self.state.serialize_mods(part) & 0xff;
        [xkb::STATE_MODS_DEPRESSED, xkb::STATE_MODS_LATCHED, xkb::STATE_MODS_LOCKED, xkb::STATE_MODS_EFFECTIVE].map(get)
    }

    /// The same for layouts.
    pub fn layouts(&self) -> [u32; 4] {
        let get = |part| self.state.serialize_layout(part);
        [xkb::STATE_LAYOUT_DEPRESSED, xkb::STATE_LAYOUT_LATCHED, xkb::STATE_LAYOUT_LOCKED, xkb::STATE_LAYOUT_EFFECTIVE]
            .map(get)
    }

    /// Modifiers that keys with this symbol switch.
    pub fn modifiers_of(&self, symbol: u32) -> u8 {
        let table = self.table();
        let has = |k: &&usize| table.keys[**k - 8].syms.contains(&symbol);
        (8..256).collect::<Vec<usize>>().iter().filter(has).fold(0, |a, k| a | table.modifiers[*k])
    }

    pub fn table(&self) -> &Table {
        self.table.get_or_init(|| self.make_table())
    }

    fn make_table(&self) -> Table {
        let mut modifiers = vec![0; 256];
        for (i, keys) in self.modifiers.iter().enumerate() {
            keys.iter().filter(|k| **k != 0).for_each(|k| modifiers[*k as usize] |= 1 << i);
        }
        // For every key and layout, what every combination of modifiers does.
        let codes: Vec<xkb::Keycode> = (8..=255u32).map(xkb::Keycode::new).collect();
        let layouts: Vec<u32> = codes.iter().map(|k| self.keymap.num_layouts_for_key(*k).min(MAX_LAYOUTS)).collect();
        let mut levels: Vec<Vec<Vec<u8>>> = layouts.iter().map(|n| vec![vec![0; 256]; *n as usize]).collect();
        let mut state = xkb::State::new(&self.keymap);
        for mods in 0..256 {
            state.update_mask(mods, 0, 0, 0, 0, 0);
            for (code, levels) in codes.iter().zip(&mut levels) {
                for (layout, levels) in levels.iter_mut().enumerate() {
                    let level = state.key_get_level(*code, layout as u32);
                    // Or none, if there is nothing for this combination.
                    levels[mods as usize] = u8::try_from(level).unwrap_or(0);
                }
            }
        }

        let names = self.keymap.layouts().take(MAX_LAYOUTS as usize);
        let mut table = Table {
            types: vec![],
            type_names: ["ONE_LEVEL", "TWO_LEVEL", "ALPHABETIC", "KEYPAD"].map(String::from).to_vec(),
            keys: vec![],
            key_names: vec![],
            layouts: names.map(String::from).collect(),
            modifiers,
            named: vec![],
        };
        // The first four are always there, for apps that make up a key.
        let first = |k: &u8| self.keymap.key_get_syms_by_level((*k as u32).into(), 0, 0).first().map(|s| s.raw());
        let num = (8..=255).find(|k| first(k) == Some(NAMED[0].1)).map_or(0, |k| table.modifiers[k as usize]);
        table.types.push(key_type(0, 1, [].into_iter()));
        table.types.push(key_type(1, 2, [(1, 1)].into_iter()));
        table.types.push(key_type(3, 2, [(1, 1), (2, 1)].into_iter()));
        table.types.push(key_type(1 | num, 2, [(1, 1), (num, 1)].into_iter()));

        for ((code, layouts), levels) in codes.iter().zip(layouts).zip(levels) {
            let counts: Vec<u32> = (0..layouts).map(|l| self.keymap.num_levels_for_key(*code, l).min(255)).collect();
            let width = counts.iter().max().copied().unwrap_or(0);
            let mut key = KeySymMap { kt_index: [0; 4], group_info: layouts as u8, width: width as u8, syms: vec![] };
            for (layout, count) in counts.iter().enumerate() {
                key.kt_index[layout] = table.type_for((*count).max(1) as u8, &levels[layout]);
                key.syms.extend((0..width).map(|level| {
                    let all = self.keymap.key_get_syms_by_level(*code, layout as u32, level);
                    all.first().filter(|_| level < *count).map_or(0, |s| s.raw())
                }));
            }
            table.keys.push(key);
            let mut name = [0; 4];
            let text = self.keymap.key_get_name(*code).unwrap_or("");
            name.iter_mut().zip(text.bytes()).for_each(|(n, b)| *n = b);
            table.key_names.push(name);
        }
        for (name, symbol) in NAMED {
            let has = |k: &u8| table.modifiers[*k as usize] != 0 && table.keys[*k as usize - 8].syms.contains(&symbol);
            let keys: Vec<u8> = (8..=255).filter(has).collect();
            // Several can be on one key. The plain one says which it is.
            let plain = keys.iter().find(|k| first(k) == Some(symbol)).or(keys.first());
            let mods = plain.map_or(0, |k| table.modifiers[*k as usize]);
            table.named.push(Named { name, mods, keys });
        }
        table
    }

    pub fn repeats(&self, code: u8) -> bool {
        self.keymap.key_repeats((code as u32).into())
    }

    /// What is on a key in the core table, for those who know the extension:
    /// two of the first layout, two of the second, and two more of each.
    pub fn both_layouts(&self, code: u8) -> [u32; 8] {
        let key = &self.table().keys[code.max(8) as usize - 8];
        let get = |layout: usize, level: usize| {
            let width = key.width as usize;
            let layout = if layout < key.group_info as usize { layout } else { 0 };
            if level < width {
                key.syms[layout * width + level]
            } else {
                0
            }
        };
        [get(0, 0), get(0, 1), get(1, 0), get(1, 1), get(0, 2), get(0, 3), get(1, 2), get(1, 3)]
    }

    /// What is on a key, for others.
    pub fn symbols(&self, code: u8) -> [u32; 4] {
        let code = xkb::Keycode::new(code as u32);
        let count = self.keymap.num_layouts_for_key(code);
        if count == 0 {
            return [0; 4];
        }
        let layout = if self.layout < count { self.layout } else { self.layout % count };
        std::array::from_fn(|level| {
            let all = self.keymap.key_get_syms_by_level(code, layout, level as u32);
            match all.first().map_or(0, |s| s.raw()) {
                LEVEL3_SHIFT => MODE_SWITCH,
                s => s,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table() {
        let mut k = Keymap::with_layout("de,ru").unwrap();
        // Q with @ on AltGr.
        assert_eq!(k.symbols(24)[..3], [0x71, 0x51, 0x40]);
        assert_eq!(k.symbols(108)[0], MODE_SWITCH);
        assert!(k.modifiers[0].contains(&50) && k.modifiers[2].contains(&37) && k.modifiers[7].contains(&108));
        assert!(!k.update(50, true));
        assert_eq!((k.active(), k.repeats(24), k.repeats(50)), (1, true, false));
        k.update(66, true);
        k.release();
        assert_eq!(k.active(), 2);

        // The whole thing: Q, by the modifiers of its type.
        let t = k.table();
        assert_eq!((t.layouts.len(), t.types.len() < 30, t.keys.len(), t.modifiers[50]), (2, true, 248, 1));
        let q = &t.keys[24 - 8];
        assert_eq!((q.group_info, q.width >= 4, &t.key_names[24 - 8]), (2, true, b"AD01"));
        assert_eq!(q.syms[q.width as usize], 0x6ca);
        let kind = &t.types[q.kt_index[0] as usize];
        let on = |mods: u16| kind.map.iter().find(|e| e.mods_mask == mods.into()).map_or(0, |e| e.level);
        assert_eq!([0, 1, 2, 0x80].map(|m| q.syms[on(m) as usize]), [0x71, 0x51, 0x51, 0x40]);
        // Control doesn't choose anything.
        assert_eq!(u16::from(kind.mods_mask) & 4, 0);
        let named = |n: &str| t.named.iter().find(|m| m.name == n).unwrap().mods;
        assert_eq!((named("NumLock"), named("Alt"), named("Super"), named("LevelThree")), (0x10, 8, 0x40, 0x80));
        assert_eq!((k.modifiers_of(0xffe5), k.both_layouts(24)[2]), (2, 0x6ca));
    }
}
