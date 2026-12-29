// SPDX-License-Identifier: MIT
//! Keys as win32 knows them: a scan code, which says where a key is, and a
//! virtual key, which says what it is for.
use bw32::keyboard::{KeyInfo, Keys, DEAD};
use bw_abi::{In, Keep, Out, State};
use std::collections::BTreeSet;
use std::io::{Error, Result};
use xkbcommon::xkb;

const CAPS: u32 = 0x14;
const NUM: u32 = 0x90;
const LEFT_CTRL: (u32, u32) = (0x1d, 0xa2);
const RIGHT_ALT: u32 = 100;

/// Accents that wait for a letter, from this symbol on.
const FIRST_DEAD: u32 = 0xfe50;
const DEAD_ACCENTS: [char; 13] = ['`', '´', '^', '~', '¯', '˘', '˙', '¨', '˚', '˝', 'ˇ', '¸', '˛'];

/// Virtual keys whose meaning depends on the layout, for keys where the US one
/// has punctuation.
const PUNCTUATION: [(u32, u32); 12] = [
    (12, 0xbd),
    (13, 0xbb),
    (26, 0xdb),
    (27, 0xdd),
    (39, 0xba),
    (40, 0xde),
    (41, 0xc0),
    (43, 0xdc),
    (51, 0xbc),
    (52, 0xbe),
    (53, 0xbf),
    (86, 0xe2),
];

/// Letters on the US layout, by row.
const ROWS: [(u32, &str); 3] = [(16, "QWERTYUIOP"), (30, "ASDFGHJKL"), (44, "ZXCVBNM")];

/// Other keys, which mean the same on all layouts: the kernel's code, the scan
/// code, and the virtual key.
const FIXED: [(u32, u32, u32); 86] = [
    (1, 0x01, 0x1b),
    (14, 0x0e, 0x08),
    (15, 0x0f, 0x09),
    (28, 0x1c, 0x0d),
    (29, 0x1d, 0xa2),
    (42, 0x2a, 0xa0),
    (54, 0x36, 0xa1),
    (55, 0x37, 0x6a),
    (56, 0x38, 0xa4),
    (57, 0x39, 0x20),
    (58, 0x3a, CAPS),
    (59, 0x3b, 0x70),
    (60, 0x3c, 0x71),
    (61, 0x3d, 0x72),
    (62, 0x3e, 0x73),
    (63, 0x3f, 0x74),
    (64, 0x40, 0x75),
    (65, 0x41, 0x76),
    (66, 0x42, 0x77),
    (67, 0x43, 0x78),
    (68, 0x44, 0x79),
    (69, 0xe045, NUM),
    (70, 0x46, 0x91),
    (74, 0x4a, 0x6d),
    (78, 0x4e, 0x6b),
    (87, 0x57, 0x7a),
    (88, 0x58, 0x7b),
    (89, 0x73, 0xc1),
    (92, 0x79, 0x1c),
    (93, 0x70, 0x15),
    (94, 0x7b, 0x1d),
    (96, 0xe01c, 0x0d),
    (97, 0xe01d, 0xa3),
    (98, 0xe035, 0x6f),
    (99, 0xe037, 0x2c),
    (100, 0xe038, 0xa5),
    (102, 0xe047, 0x24),
    (103, 0xe048, 0x26),
    (104, 0xe049, 0x21),
    (105, 0xe04b, 0x25),
    (106, 0xe04d, 0x27),
    (107, 0xe04f, 0x23),
    (108, 0xe050, 0x28),
    (109, 0xe051, 0x22),
    (110, 0xe052, 0x2d),
    (111, 0xe053, 0x2e),
    (113, 0xe020, 0xad),
    (114, 0xe02e, 0xae),
    (115, 0xe030, 0xaf),
    (117, 0x59, 0x92),
    (119, 0x45, 0x13),
    (121, 0x7e, 0xc2),
    (122, 0xf2, 0x15),
    (123, 0xf1, 0x19),
    (124, 0x7d, 0xdc),
    (125, 0xe05b, 0x5b),
    (126, 0xe05c, 0x5c),
    (127, 0xe05d, 0x5d),
    (140, 0xe021, 0xb7),
    (142, 0xe05f, 0x5f),
    (155, 0xe06c, 0xb4),
    (156, 0xe066, 0xab),
    (158, 0xe06a, 0xa6),
    (159, 0xe069, 0xa7),
    (163, 0xe019, 0xb0),
    (164, 0xe022, 0xb3),
    (165, 0xe010, 0xb1),
    (166, 0xe024, 0xb2),
    (172, 0xe032, 0xac),
    (173, 0xe067, 0xa8),
    (217, 0xe065, 0xaa),
    (226, 0xe06d, 0xb5),
    (128, 0xe068, 0xa9),
    (183, 0x64, 0x7c),
    (184, 0x65, 0x7d),
    (185, 0x66, 0x7e),
    (186, 0x67, 0x7f),
    (187, 0x68, 0x80),
    (188, 0x69, 0x81),
    (189, 0x6a, 0x82),
    (190, 0x6b, 0x83),
    (191, 0x6c, 0x84),
    (192, 0x6d, 0x85),
    (193, 0x6e, 0x86),
    (194, 0x76, 0x87),
    // Used by nothing else, so that the table has an end.
    (0, 0, 0),
];

/// The number block: with Num Lock, and without.
const NUMBERS: [(u32, u32, u32); 11] = [
    (71, 0x67, 0x24),
    (72, 0x68, 0x26),
    (73, 0x69, 0x21),
    (75, 0x64, 0x25),
    (76, 0x65, 0x0c),
    (77, 0x66, 0x27),
    (79, 0x61, 0x23),
    (80, 0x62, 0x28),
    (81, 0x63, 0x22),
    (82, 0x60, 0x2d),
    (83, 0x6e, 0x2e),
];

pub struct Keyboard {
    keymap: xkb::Keymap,
    state: xkb::State,
    layout: u32,
    pub keys: Keys,
    /// The keys that are down
    down: BTreeSet<u32>,
}

/// The modifiers and layouts that are held, latched and locked. The layouts themselves are loaded again.
const MODS: [xkb::StateComponent; 3] = [xkb::STATE_MODS_DEPRESSED, xkb::STATE_MODS_LATCHED, xkb::STATE_MODS_LOCKED];
const LAYOUTS: [xkb::StateComponent; 3] =
    [xkb::STATE_LAYOUT_DEPRESSED, xkb::STATE_LAYOUT_LATCHED, xkb::STATE_LAYOUT_LOCKED];

impl Keep for Keyboard {
    fn write(&self, out: &mut Out) -> State {
        let mods = MODS.map(|part| self.state.serialize_mods(part));
        let layouts = LAYOUTS.map(|part| self.state.serialize_layout(part));
        (self.down.clone(), mods, layouts).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let (down, mods, layouts): (BTreeSet<u32>, [u32; 3], [u32; 3]) = Keep::read(state, from)?;
        let mut k = Keyboard::new().map_err(|e| e.to_string())?;
        k.resume(down, mods, layouts);
        Ok(k)
    }
}

fn code(kernel: u32) -> xkb::Keycode {
    xkb::Keycode::new(kernel + 8)
}

impl Keyboard {
    /// The layout comes from the `XKB_DEFAULT_*` variables, or else is US.
    pub fn new() -> Result<Keyboard> {
        Keyboard::with_layout("")
    }

    fn with_layout(layout: &str) -> Result<Keyboard> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        let keymap = xkb::Keymap::new_from_names(&context, "", "", layout, "", None, flags)
            .ok_or_else(|| Error::other("can't load the keyboard layout"))?;
        let mut k = Keyboard {
            state: xkb::State::new(&keymap),
            keymap,
            layout: 0,
            keys: Keys::default(),
            down: BTreeSet::new(),
        };
        k.keys = k.make_keys();
        Ok(k)
    }

    fn resume(&mut self, down: BTreeSet<u32>, mods: [u32; 3], layouts: [u32; 3]) {
        // It has to know which keys hold what, for when they go up.
        down.iter().for_each(|k| _ = self.state.update_key(code(*k), xkb::KeyDirection::Down));
        let ([held, latched, locked], [a, b, c]) = (mods, layouts);
        self.state.update_mask(held, latched, locked, a, b, c);
        self.down = down;
        self.layout = self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        self.keys = self.make_keys();
    }

    /// Returns whether the layout is another one now.
    pub fn update(&mut self, kernel: u32, pressed: bool) -> bool {
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        self.state.update_key(code(kernel), direction);
        if pressed {
            self.down.insert(kernel);
        } else {
            self.down.remove(&kernel);
        }
        let layout = self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        let changed = std::mem::replace(&mut self.layout, layout) != layout;
        if changed {
            self.keys = self.make_keys();
        }
        changed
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
    }

    pub fn repeats(&self, kernel: u32) -> bool {
        self.keymap.key_repeats(code(kernel))
    }

    /// The scan codes and virtual keys for a key, in the order they go down.
    pub fn translate(&self, kernel: u32) -> Vec<(u32, u32)> {
        let on = |name: &str| self.state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        if let Some((_, number, other)) = NUMBERS.iter().find(|n| n.0 == kernel) {
            let number_wanted = on(xkb::MOD_NAME_NUM) && !on(xkb::MOD_NAME_SHIFT);
            return vec![(kernel, if number_wanted { *number } else { *other })];
        }
        if let Some((_, scan, key)) = FIXED.iter().find(|f| f.0 == kernel && kernel != 0) {
            let mut all = vec![(*scan, *key)];
            if kernel == RIGHT_ALT && self.keys.altgr {
                all.insert(0, LEFT_CTRL);
            }
            return all;
        }
        self.keys.by_scan(kernel).map(|k| (k.scan, k.key)).into_iter().collect()
    }

    /// What a key types with these modifiers.
    fn symbol(&self, state: &mut xkb::State, kernel: u32, names: &[&str]) -> u32 {
        let index = |name: &&str| Some(self.keymap.mod_get_index(*name)).filter(|i| *i < 32);
        let mods = names.iter().filter_map(index).fold(0, |a, i| a | 1 << i);
        state.update_mask(mods, 0, 0, 0, 0, self.layout);
        let symbol = state.key_get_one_sym(code(kernel)).raw();
        if let Some(accent) = symbol.checked_sub(FIRST_DEAD).and_then(|i| DEAD_ACCENTS.get(i as usize)) {
            return *accent as u32 | DEAD;
        }
        xkb::keysym_to_utf32(symbol.into())
    }

    fn make_keys(&self) -> Keys {
        let state = &mut xkb::State::new(&self.keymap);
        // Where keys that type something can be. Their scan codes are the same
        // as the kernel's.
        let places = (2..=13).chain(16..=27).chain(30..=41).chain(43..=53).chain([86]);
        let (shift, gr, caps) = (xkb::MOD_NAME_SHIFT, "Mod5", xkb::MOD_NAME_CAPS);
        let mut keys: Vec<KeyInfo> = vec![];
        for kernel in places {
            let types = [vec![], vec![shift], vec![gr], vec![shift, gr]].map(|m| self.symbol(state, kernel, &m));
            let with_caps = self.symbol(state, kernel, &[caps]);
            // The same again with AltGr means that it does nothing.
            let gr_types = if types[2..] == types[..2] { [0, 0] } else { [types[2], types[3]] };
            let gr_types = if gr_types[0] == gr_types[1] { [gr_types[0], 0] } else { gr_types };
            let types = [types[0], types[1], gr_types[0], gr_types[1]];
            if types.iter().any(|t| *t != 0) {
                let caps = types[0] != types[1] && with_caps == types[1];
                keys.push(KeyInfo { scan: kernel, key: 0, types, caps });
            }
        }
        // Even layouts without AltGr have something on the extra key of European
        // keyboards.
        let altgr = keys.iter().any(|k| k.types[2] != 0 && k.scan != 86);
        if !altgr {
            keys.iter_mut().for_each(|k| k.types[2..].fill(0));
        }
        // Letters and digits first, then what is known by its character, then the
        // rest where the US layout has them, and at last whatever is free.
        let us_letter = |scan: u32| {
            let row = ROWS.iter().rfind(|r| r.0 <= scan)?;
            row.1.as_bytes().get((scan - row.0) as usize).map(|b| *b as u32)
        };
        let latin = keys.iter().filter(|k| matches!(k.types[0], 0x61..=0x7a)).count() > 20;
        type Rule<'a> = &'a dyn Fn(&KeyInfo) -> Option<u32>;
        let rules: [Rule; 4] = [
            &|k| match (k.scan, k.types[0]) {
                (2..=10, _) => Some(0x30 + k.scan - 1),
                (11, _) => Some(0x30),
                (_, c @ 0x61..=0x7a) => Some(c - 0x20),
                (scan, _) if !latin => us_letter(scan),
                _ => None,
            },
            &|k| {
                let known = [('+', 0xbb), ('=', 0xbb), ('-', 0xbd), (',', 0xbc), ('.', 0xbe)];
                known.iter().find(|(c, _)| *c as u32 == k.types[0]).map(|(_, key)| *key)
            },
            &|k| PUNCTUATION.iter().find(|p| p.0 == k.scan).map(|p| p.1),
            &|k| us_letter(k.scan),
        ];
        let mut taken: Vec<u32> = vec![];
        for rule in rules {
            for k in keys.iter_mut().filter(|k| k.key == 0) {
                if let Some(key) = rule(k).filter(|key| !taken.contains(key)) {
                    k.key = key;
                    taken.push(key);
                }
            }
        }
        let mut free = PUNCTUATION.iter().map(|p| p.1).chain([0xdf]).filter(|k| !taken.contains(k));
        keys.iter_mut().filter(|k| k.key == 0).for_each(|k| k.key = free.next().unwrap_or(0));
        Keys { keys, altgr }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        let get = |k: &Keyboard, scan| *k.keys.by_scan(scan).unwrap();
        let us = Keyboard::with_layout("us").unwrap();
        assert!(!us.keys.altgr);
        let q = get(&us, 16);
        assert_eq!((q.key, q.types, q.caps), (0x51, [0x71, 0x51, 0, 0], true));
        assert_eq!((get(&us, 3).key, get(&us, 3).types[1], get(&us, 3).caps), (0x32, 0x40, false));
        assert!(PUNCTUATION.iter().filter(|p| p.0 != 86).all(|p| get(&us, p.0).key == p.1));
        assert_eq!(us.translate(100), [(0xe038, 0xa5)]);

        let de = Keyboard::with_layout("de").unwrap();
        assert!(de.keys.altgr);
        assert_eq!((get(&de, 21).key, get(&de, 16).types[2]), (0x5a, 0x40));
        assert_eq!((get(&de, 13).types[0], get(&de, 27).key), ('´' as u32 | DEAD, 0xbb));
        assert_eq!(de.translate(100), [(0x1d, 0xa2), (0xe038, 0xa5)]);

        let fr = Keyboard::with_layout("fr").unwrap();
        assert_eq!((get(&fr, 2).key, get(&fr, 2).types[1], get(&fr, 16).key), (0x31, 0x31, 0x41));
        let mut ru = Keyboard::with_layout("us,ru").unwrap();
        ru.layout = 1;
        ru.keys = ru.make_keys();
        assert_eq!((get(&ru, 16).key, get(&ru, 16).types[0]), (0x51, 0x439));
        for k in [&us, &de, &fr, &ru] {
            let mut keys: Vec<u32> = k.keys.keys.iter().map(|k| k.key).collect();
            keys.sort();
            assert!(keys[0] != 0 && keys.windows(2).all(|w| w[0] != w[1]), "{keys:x?}");
        }
    }

    #[test]
    fn goes_on() {
        let mut k = Keyboard::with_layout("us").unwrap();
        // Caps Lock, and Shift is held.
        [(58, true), (58, false), (42, true)].iter().for_each(|(key, pressed)| _ = k.update(*key, *pressed));
        let mut next = Keyboard::with_layout("us").unwrap();
        let mods = MODS.map(|part| k.state.serialize_mods(part));
        next.resume(k.down.clone(), mods, LAYOUTS.map(|part| k.state.serialize_layout(part)));
        assert_eq!(MODS.map(|part| next.state.serialize_mods(part)), mods);
        next.update(42, false);
        k.update(42, false);
        let mods = MODS.map(|part| k.state.serialize_mods(part));
        assert!(mods[0] == 0 && mods[2] != 0);
        assert_eq!(MODS.map(|part| next.state.serialize_mods(part)), mods);
    }

    #[test]
    fn number_block() {
        let mut k = Keyboard::with_layout("us").unwrap();
        assert_eq!(k.translate(71), [(71, 0x24)]);
        k.update(69, true);
        k.update(69, false);
        assert_eq!(k.translate(71), [(71, 0x67)]);
        k.update(42, true);
        assert_eq!(k.translate(71), [(71, 0x24)]);
    }
}
