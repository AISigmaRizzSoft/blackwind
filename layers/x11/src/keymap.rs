// SPDX-License-Identifier: MIT
//! The keyboard as the core protocol describes it: a table of what is on each
//! key, and eight modifiers.
//!
//! The table has the current layout only, and apps are told when it changes.
//! What AltGr types is in the second group, which apps know how to reach
//! without any extension.
use std::io::{Error, Result};
use xkbcommon::xkb;

pub const PER_KEY: u8 = 4;
/// For AltGr: the key that chooses the second group.
const MODE_SWITCH: u32 = 0xff7e;
const LEVEL3_SHIFT: u32 = 0xfe03;

pub struct Keymap {
    keymap: xkb::Keymap,
    state: xkb::State,
    layout: u32,
    /// Keys for each modifier, equally many.
    pub modifiers: [Vec<u8>; 8],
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
        Ok(Keymap { state: xkb::State::new(&keymap), keymap, layout: 0, modifiers })
    }

    /// Takes the codes of the protocol, which are 8 higher than the kernel's.
    /// Returns whether the table is different now.
    pub fn update(&mut self, code: u8, pressed: bool) -> bool {
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        self.state.update_key((code as u32).into(), direction);
        let layout = self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        std::mem::replace(&mut self.layout, layout) != layout
    }

    /// All keys are up. What is locked stays.
    pub fn release(&mut self) {
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        let layout = self.state.serialize_layout(xkb::STATE_LAYOUT_LOCKED);
        self.state = xkb::State::new(&self.keymap);
        self.state.update_mask(0, 0, locked, 0, 0, layout);
        self.layout = self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
    }

    pub fn active(&self) -> u16 {
        self.state.serialize_mods(xkb::STATE_MODS_EFFECTIVE) as u16 & 0xff
    }

    pub fn repeats(&self, code: u8) -> bool {
        self.keymap.key_repeats((code as u32).into())
    }

    /// What is on a key.
    pub fn symbols(&self, code: u8) -> [u32; PER_KEY as usize] {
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
    }
}
