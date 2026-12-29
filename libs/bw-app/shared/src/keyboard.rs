// SPDX-License-Identifier: MIT
//! From physical keys to what they mean and type.
use interface::keyboard::Stroke;
use knight::{Key, Modifiers};
use std::io::{Error, Result};
use xkbcommon::xkb::{self, compose, keysyms as sym};

pub struct Keyboard {
    keymap: xkb::Keymap,
    state: xkb::State,
    /// For keys such as ´ that wait for a letter.
    compose: Option<compose::State>,
}

impl Keyboard {
    /// The layout comes from the `XKB_DEFAULT_*` variables, or else is US.
    pub fn new() -> Result<Keyboard> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        let keymap = xkb::Keymap::new_from_names(&context, "", "", "", "", None, flags);
        Keyboard::with(&context, keymap)
    }

    /// With a layout in xkbcommon's own format.
    pub fn from_text(layout: String) -> Result<Keyboard> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let (format, flags) = (xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(&context, layout, format, flags);
        Keyboard::with(&context, keymap)
    }

    fn with(context: &xkb::Context, keymap: Option<xkb::Keymap>) -> Result<Keyboard> {
        let keymap = keymap.ok_or_else(|| Error::other("can't load the keyboard layout"))?;
        let language = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(std::env::var_os);
        // Does without where there are no such tables.
        let table =
            compose::Table::new_from_locale(context, &language.unwrap_or("C.UTF-8".into()), compose::COMPILE_NO_FLAGS);
        let compose = table.ok().map(|t| compose::State::new(&t, compose::STATE_NO_FLAGS));
        Ok(Keyboard { state: xkb::State::new(&keymap), keymap, compose })
    }

    /// All keys are up, as far as this window knows.
    pub fn reset(&mut self) {
        self.state = xkb::State::new(&self.keymap);
        self.compose.iter_mut().for_each(|c| c.reset());
    }

    pub fn update(&mut self, code: u32, pressed: bool) {
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        self.state.update_key((code + 8).into(), direction);
    }

    /// Someone else keeps track of modifiers: held, latched, locked, and the layout.
    pub fn set(&mut self, held: u32, latched: u32, locked: u32, layout: u32) {
        self.state.update_mask(held, latched, locked, 0, 0, layout);
    }

    /// The compositor knows them, since other windows may have had the keyboard.
    pub fn set_locks(&mut self, on: u32) {
        let bit = |name: &str| 1u32.checked_shl(self.keymap.mod_get_index(name)).unwrap_or(0);
        let (caps, num) = (bit(xkb::MOD_NAME_CAPS), bit(xkb::MOD_NAME_NUM));
        let get = |part| self.state.serialize_mods(part);
        let mut locked = get(xkb::STATE_MODS_LOCKED) & !(caps | num);
        locked |= if on & bw_native::CAPS_LOCK != 0 { caps } else { 0 };
        locked |= if on & bw_native::NUM_LOCK != 0 { num } else { 0 };
        let (held, latched) = (get(xkb::STATE_MODS_DEPRESSED), get(xkb::STATE_MODS_LATCHED));
        let [a, b, c] = [xkb::STATE_LAYOUT_DEPRESSED, xkb::STATE_LAYOUT_LATCHED, xkb::STATE_LAYOUT_LOCKED]
            .map(|part| self.state.serialize_layout(part));
        self.state.update_mask(held, latched, locked, a, b, c);
    }

    pub fn lock_key(&self, lock: u32) -> u32 {
        let symbol = match lock {
            bw_native::CAPS_LOCK => sym::KEY_Caps_Lock,
            bw_native::NUM_LOCK => sym::KEY_Num_Lock,
            _ => sym::KEY_Scroll_Lock,
        };
        let has = |code: &u32| {
            self.keymap.key_get_syms_by_level((code + 8).into(), 0, 0).first().is_some_and(|s| s.raw() == symbol)
        };
        (1..=247).find(has).unwrap_or(0)
    }

    /// Modifiers as X11 has them: shift 1, caps lock 2, ctrl 4, alt 8, super 64.
    pub fn mask(&self) -> u32 {
        self.state.serialize_mods(xkb::STATE_MODS_EFFECTIVE) & 0xff
    }

    /// Whether holding this key repeats it.
    pub fn repeats(&self, code: u32) -> bool {
        self.keymap.key_repeats((code + 8).into())
    }

    /// What is on a key, for when it goes up.
    pub fn plain(&self, code: u32) -> Stroke {
        Stroke { symbol: self.state.key_get_one_sym((code + 8).into()).raw(), ..Default::default() }
    }

    /// What pressing a key means now.
    pub fn stroke(&mut self, code: u32) -> Stroke {
        let code = xkb::Keycode::new(code + 8);
        let on = |name| self.state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        let modifiers =
            Modifiers { shift: on(xkb::MOD_NAME_SHIFT), ctrl: on(xkb::MOD_NAME_CTRL), alt: on(xkb::MOD_NAME_ALT) };
        let shortcut = modifiers.ctrl || modifiers.alt || on(xkb::MOD_NAME_LOGO);
        let symbol = self.state.key_get_one_sym(code);
        let key = match symbol.raw() {
            sym::KEY_Tab | sym::KEY_ISO_Left_Tab => Some(Key::Tab),
            sym::KEY_Return | sym::KEY_KP_Enter => Some(Key::Enter),
            sym::KEY_Escape => Some(Key::Escape),
            sym::KEY_space => Some(Key::Space),
            sym::KEY_BackSpace => Some(Key::Backspace),
            sym::KEY_Delete | sym::KEY_KP_Delete => Some(Key::Delete),
            sym::KEY_Left | sym::KEY_KP_Left => Some(Key::Left),
            sym::KEY_Right | sym::KEY_KP_Right => Some(Key::Right),
            sym::KEY_Up | sym::KEY_KP_Up => Some(Key::Up),
            sym::KEY_Down | sym::KEY_KP_Down => Some(Key::Down),
            sym::KEY_Home | sym::KEY_KP_Home => Some(Key::Home),
            sym::KEY_End | sym::KEY_KP_End => Some(Key::End),
            sym::KEY_Prior | sym::KEY_KP_Prior => Some(Key::PageUp),
            sym::KEY_Next | sym::KEY_KP_Next => Some(Key::PageDown),
            _ if shortcut => self.letter(code),
            _ => None,
        };
        if shortcut {
            return Stroke { key, modifiers, text: String::new(), symbol: symbol.raw() };
        }
        let mut text = self.state.key_get_utf8(code);
        if let Some(c) = &mut self.compose {
            if c.feed(symbol) == compose::FeedResult::Accepted {
                match c.status() {
                    compose::Status::Composing => {
                        return Stroke { modifiers, symbol: sym::KEY_Multi_key, ..Default::default() }
                    }
                    compose::Status::Composed => {
                        let text = c.utf8().unwrap_or_default();
                        c.reset();
                        return Stroke { key: None, modifiers, text, symbol: symbol.raw() };
                    }
                    compose::Status::Cancelled => {
                        c.reset();
                        return Stroke { modifiers, symbol: sym::KEY_Multi_key, ..Default::default() };
                    }
                    compose::Status::Nothing => {}
                }
            }
        }
        text.retain(|c| !c.is_control());
        Stroke { key, modifiers, text, symbol: symbol.raw() }
    }

    /// The Latin letter on a key, looking at other layouts if the current one
    /// has none. Ctrl+C should work while typing Russian.
    fn letter(&self, code: xkb::Keycode) -> Option<Key> {
        let current = self.state.key_get_layout(code);
        (std::iter::once(current).chain(0..self.keymap.num_layouts_for_key(code)))
            .flat_map(|layout| self.keymap.key_get_syms_by_level(code, layout, 0).first().copied())
            .filter_map(|s| char::from_u32(xkb::keysym_to_utf32(s)))
            .find(char::is_ascii_lowercase)
            .map(Key::Letter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyboard(layout: &str) -> Keyboard {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        let keymap = xkb::Keymap::new_from_names(&context, "", "", layout, "", None, flags).unwrap();
        let rules = "<dead_acute> <e> : \"é\"\n";
        let table = compose::Table::new_from_buffer(
            &context,
            rules,
            "C.UTF-8",
            compose::FORMAT_TEXT_V1,
            compose::COMPILE_NO_FLAGS,
        );
        let compose = table.ok().map(|t| compose::State::new(&t, compose::STATE_NO_FLAGS));
        Keyboard { state: xkb::State::new(&keymap), keymap, compose }
    }

    const CTRL: u32 = 29;
    const SHIFT: u32 = 42;

    #[test]
    fn typing_and_shortcuts() {
        let mut k = keyboard("ru,us");
        assert_eq!(k.stroke(30).text, "ф");
        k.update(SHIFT, true);
        assert_eq!(k.stroke(30).text, "Ф");
        k.update(SHIFT, false);
        k.update(CTRL, true);
        let copy = k.stroke(46);
        assert_eq!((copy.key, copy.text.as_str()), (Some(Key::Letter('c')), ""));
        k.reset();
        assert_eq!(k.stroke(28).key, Some(Key::Enter));
        assert!(k.repeats(30) && !k.repeats(SHIFT));
    }

    #[test]
    fn locks() {
        let mut k = keyboard("us");
        let keys = [bw_native::CAPS_LOCK, bw_native::NUM_LOCK, bw_native::SCROLL_LOCK].map(|l| k.lock_key(l));
        assert_eq!(keys, [58, 69, 70]);
        k.set_locks(bw_native::CAPS_LOCK | bw_native::NUM_LOCK);
        k.update(SHIFT, true);
        assert_eq!(k.stroke(30).text, "a");
        k.update(SHIFT, false);
        assert_eq!((k.stroke(30).text, k.stroke(76).text), ("A".into(), "5".into()));
        k.set_locks(0);
        assert_eq!((k.stroke(30).text, k.stroke(76).text), ("a".into(), "".into()));
    }

    #[test]
    fn dead_keys() {
        let mut k = keyboard("es");
        assert_eq!(k.stroke(40).text, "");
        assert_eq!(k.stroke(18).text, "é");
        assert_eq!(k.stroke(18).text, "e");
        // A combination that doesn't exist types nothing, like elsewhere.
        assert_eq!((k.stroke(40).text, k.stroke(45).text, k.stroke(45).text), ("".into(), "".into(), "x".into()));
    }
}
